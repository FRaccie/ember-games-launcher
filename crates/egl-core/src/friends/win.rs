//! The Windows part: starting Ember's helper without a window, its pipe, and making sure it is gone
//! afterwards.

use super::{wire, Refusal};
use serde_json::Value;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const SECURITY_IDENTIFICATION: u32 = 0x0001_0000;
/// How long the helper may take to stop by itself once told to.
const GOODBYE: Duration = Duration::from_secs(3);

/// The running processes: id and exe name in lower case. None when Windows does not say.
pub fn processes() -> Option<Vec<(u32, String)>> {
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    let mut out = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            let end = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            out.push((e.th32ProcessID, String::from_utf16_lossy(&e.szExeFile[..end]).trim().to_lowercase()));
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    Some(out)
}

/// The country of the player's Region setting in Windows, read as Ember reads it.
pub fn country() -> Option<String> {
    use windows::Win32::Globalization::{GetGeoInfoW, GetUserGeoID, GEOCLASS_NATION, GEO_ISO2};
    let mut code = [0u16; 8];
    let n = unsafe {
        let nation = GetUserGeoID(GEOCLASS_NATION);
        if nation == -1 {
            return None;
        }
        GetGeoInfoW(nation, GEO_ISO2, Some(&mut code), 0)
    };
    // The count includes the closing zero.
    (n > 1).then(|| String::from_utf16_lossy(&code[..n as usize - 1]))
}

/// A job that ends its processes when it is closed, also when the launcher itself crashes.
struct Job(HANDLE);

// SAFETY: a job handle may be used from any thread.
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

impl Job {
    fn new() -> windows::core::Result<Self> {
        use windows::Win32::System::JobObjects::*;
        unsafe {
            let job = Job(CreateJobObjectW(None, None)?);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let size = size_of_val(&limits) as u32;
            SetInformationJobObject(job.0, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size)?;
            Ok(job)
        }
    }

    fn hold(&self, child: &Child) -> windows::core::Result<()> {
        use windows::Win32::System::JobObjects::AssignProcessToJobObject;
        unsafe { AssignProcessToJobObject(self.0, HANDLE(child.as_raw_handle())) }
    }

    fn end(&self) {
        use windows::Win32::System::JobObjects::TerminateJobObject;
        let _ = unsafe { TerminateJobObject(self.0, 1) };
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// The running helper; it is gone when this is dropped.
struct Helper {
    child: Child,
    job: Arc<Job>,
}

impl Drop for Helper {
    fn drop(&mut self) {
        self.job.end();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn failed(code: &'static str) -> impl Fn(std::io::Error) -> Refusal {
    move |_| Refusal::helper(code)
}

/// Starts the helper (`command` makes its command line from the pipe's name), talks to it and ends
/// it, all before `deadline`: then it is killed, which also ends a read that still waits for it.
pub fn ask(
    command: impl FnOnce(&str) -> Command,
    bridge: &str,
    sync: &Value,
    deadline: Instant,
    clear: impl FnOnce(u32) -> Result<(), Refusal>,
) -> Result<Value, Refusal> {
    let (mut nonce, mut name) = ([0u8; 32], [0u8; 16]);
    getrandom::fill(&mut nonce).and_then(|_| getrandom::fill(&mut name)).map_err(|_| Refusal::helper("random"))?;
    let pipe = format!(r"\\.\pipe\sf4-net-{}", hex::encode(name));
    let job = Arc::new(Job::new().map_err(|_| Refusal::helper("job"))?);
    let child = command(&pipe)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(failed("helper_start"))?;
    let mut helper = Helper { child, job };
    // Before it is told anything: without these bytes the helper does nothing.
    helper.job.hold(&helper.child).map_err(|_| Refusal::helper("job"))?;
    let late = Arc::new(AtomicBool::new(false));
    let (_done, waits) = mpsc::channel::<()>();
    {
        let (job, late) = (helper.job.clone(), late.clone());
        std::thread::spawn(move || {
            let left = deadline.saturating_duration_since(Instant::now());
            if waits.recv_timeout(left) == Err(mpsc::RecvTimeoutError::Timeout) {
                late.store(true, Ordering::SeqCst);
                job.end();
            }
        });
    }
    // Kept open until the end, as the game keeps it.
    let mut stdin = helper.child.stdin.take().ok_or_else(|| Refusal::helper("helper_start"))?;
    let out = stdin
        .write_all(&wire::bootstrap(std::process::id(), &nonce))
        .map_err(failed("helper_start"))
        .and_then(|_| connect(&pipe, &mut helper.child, deadline))
        .and_then(|mut p| {
            let pid = helper.child.id();
            let out = wire::converse(&mut p, &nonce, bridge, sync, || clear(pid));
            let end = deadline.min(Instant::now() + GOODBYE);
            while Instant::now() < end && matches!(helper.child.try_wait(), Ok(None)) {
                std::thread::sleep(Duration::from_millis(20));
            }
            out
        });
    match out {
        Err(Refusal::Helper(_)) if late.load(Ordering::SeqCst) => Err(Refusal::Slow),
        out => out,
    }
}

/// Opens the helper's pipe once it is there, and makes sure the helper is at its other end.
fn connect(pipe: &str, child: &mut Child, deadline: Instant) -> Result<File, Refusal> {
    use windows::Win32::System::Pipes::GetNamedPipeServerProcessId;
    loop {
        let open = OpenOptions::new().read(true).write(true).security_qos_flags(SECURITY_IDENTIFICATION).open(pipe);
        if let Ok(p) = open {
            let mut pid = 0;
            let asked = unsafe { GetNamedPipeServerProcessId(HANDLE(p.as_raw_handle()), &mut pid) };
            return if asked.is_ok() && pid == child.id() { Ok(p) } else { Err(Refusal::helper("other_pipe")) };
        }
        if !matches!(child.try_wait(), Ok(None)) {
            return Err(Refusal::helper("helper_stopped"));
        }
        if Instant::now() >= deadline {
            return Err(Refusal::Slow);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::super::wire::tests::{sync, Fake, BRIDGE};
    use super::*;
    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::windows::named_pipe::ServerOptions;

    const PIPE: &str = "EGL_TEST_FAKE_HELPER_PIPE";
    const HANGS: &str = "EGL_TEST_FAKE_HELPER_HANGS";

    /// Not a test by itself: this test program again, as the helper the tests below start.
    #[tokio::test]
    async fn fake_helper() {
        let Ok(name) = std::env::var(PIPE) else { return };
        let mut start = [0u8; 42];
        std::io::Read::read_exact(&mut std::io::stdin(), &mut start).unwrap();
        assert_eq!(&start[..6], b"SF4N\x00\x01");
        let mut pipe = ServerOptions::new().first_pipe_instance(true).create(&name).unwrap();
        pipe.connect().await.unwrap();
        if std::env::var_os(HANGS).is_some() {
            std::future::pending::<()>().await;
        }
        let mut fake =
            Fake::new(Ok(json!({ "friends": [], "pid": u32::from_be_bytes(start[6..10].try_into().unwrap()) })));
        fake.nonce = start[10..].to_vec();
        let mut buf = [0u8; 4096];
        while !fake.asked.iter().any(|a| a == "shutdown") {
            let n = pipe.read(&mut buf).await.unwrap();
            fake.write_all(&buf[..n]).unwrap();
            let out: Vec<u8> = fake.out.drain(..).collect();
            pipe.write_all(&out).await.unwrap();
        }
    }

    fn helper(hangs: bool) -> impl FnOnce(&str) -> Command {
        move |pipe| {
            let mut c = Command::new(std::env::current_exe().unwrap());
            c.args(["friends::win::tests::fake_helper", "--exact", "--nocapture"]).env(PIPE, pipe);
            if hangs {
                c.env(HANGS, "1");
            }
            c
        }
    }

    fn gone(pid: u32) -> bool {
        !processes().unwrap().iter().any(|(p, _)| *p == pid)
    }

    #[test]
    fn talks_to_a_helper_and_leaves_none_behind() {
        let mut pid = 0;
        let end = Instant::now() + Duration::from_secs(20);
        let out = ask(helper(false), BRIDGE, &sync(), end, |p| {
            pid = p;
            Ok(())
        });
        assert_eq!(out, Ok(json!({ "friends": [], "pid": std::process::id() })));
        assert!(pid != 0 && gone(pid));
    }

    #[test]
    fn a_helper_that_hangs_is_ended_in_time() {
        let start = Instant::now();
        let out = ask(helper(true), BRIDGE, &sync(), start + Duration::from_secs(3), |_| Ok(()));
        assert_eq!(out, Err(Refusal::Slow));
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_helper_that_does_not_start_is_said() {
        let end = Instant::now() + Duration::from_secs(5);
        let out = ask(|_| Command::new(r"C:\no\such\sf4-net.exe"), BRIDGE, &sync(), end, |_| Ok(()));
        assert_eq!(out, Err(Refusal::helper("helper_start")));
    }

    #[test]
    fn windows_says_what_runs() {
        let me = std::process::id();
        assert!(processes().unwrap().iter().any(|(p, n)| *p == me && n.ends_with(".exe")));
    }
}
