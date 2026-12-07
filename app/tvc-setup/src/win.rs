//! What the setup needs from Windows: the per-user registry entries, shortcuts, message boxes, Authenticode and file
//! versions, and starting a program that may ask for elevation. Other systems get stubs (the setup is Windows only;
//! they only let the workspace build there).

/// Signer details of a file whose Authenticode signature Windows trusts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signer {
    /// The signing certificate's subject name (CN), e.g. "Microsoft Corporation".
    pub name: String,
    /// Its organisation (O).
    pub org: String,
    /// The root of its chain, by name.
    pub root: String,
}

/// How a started program ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ran {
    Exit(u32),
    /// The permission prompt was refused (the program never started).
    Refused,
}

#[cfg(windows)]
mod imp {
    use super::{Ran, Signer};
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);
    const WINTRUST_ACTION_GENERIC_VERIFY_V2: Guid =
        Guid(0x00aac56b, 0xcd44, 0x11d0, [0x8c, 0xc2, 0x00, 0xc0, 0x4f, 0xc2, 0x95, 0xee]);

    #[repr(C)]
    struct WintrustFileInfo {
        cb: u32,
        path: *const u16,
        file: *mut c_void,
        known_subject: *mut Guid,
    }
    #[repr(C)]
    struct WintrustData {
        cb: u32,
        policy_callback: *mut c_void,
        sip_client: *mut c_void,
        ui_choice: u32,
        revocation_checks: u32,
        union_choice: u32,
        file: *mut WintrustFileInfo,
        state_action: u32,
        state: *mut c_void,
        url_reference: *mut u16,
        prov_flags: u32,
        ui_context: u32,
        signature_settings: *mut c_void,
    }
    #[repr(C)]
    struct ProviderSigner {
        cb: u32,
        verify_as_of: [u32; 2],
        cert_count: u32,
        certs: *mut c_void,
    }
    /// The start of CRYPT_PROVIDER_CERT (only read through a pointer Windows gives).
    #[repr(C)]
    struct ProviderCert {
        cb: u32,
        cert: *const c_void,
    }
    #[repr(C)]
    struct ShellExecuteInfo {
        cb: u32,
        mask: u32,
        hwnd: *mut c_void,
        verb: *const u16,
        file: *const u16,
        params: *const u16,
        dir: *const u16,
        show: i32,
        inst_app: *mut c_void,
        id_list: *mut c_void,
        class: *const u16,
        hkey_class: *mut c_void,
        hot_key: u32,
        icon: *mut c_void,
        process: *mut c_void,
    }

    #[link(name = "wintrust")]
    extern "system" {
        fn WinVerifyTrust(hwnd: *mut c_void, action: *mut Guid, data: *mut c_void) -> i32;
        fn WTHelperProvDataFromStateData(state: *mut c_void) -> *mut c_void;
        fn WTHelperGetProvCertFromChain(signer: *mut ProviderSigner, idx: u32) -> *mut ProviderCert;
        fn WTHelperGetProvSignerFromChain(
            data: *mut c_void,
            signer: u32,
            counter: i32,
            idx: u32,
        ) -> *mut ProviderSigner;
    }
    #[link(name = "crypt32")]
    extern "system" {
        fn CertGetNameStringW(
            cert: *const c_void,
            kind: u32,
            flags: u32,
            para: *const c_void,
            out: *mut u16,
            n: u32,
        ) -> u32;
    }
    #[link(name = "version")]
    extern "system" {
        fn GetFileVersionInfoSizeW(file: *const u16, handle: *mut u32) -> u32;
        fn GetFileVersionInfoW(file: *const u16, handle: u32, len: u32, data: *mut c_void) -> i32;
        fn VerQueryValueW(block: *const c_void, sub: *const u16, out: *mut *mut c_void, len: *mut u32) -> i32;
    }
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteExW(info: *mut ShellExecuteInfo) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn WaitForSingleObject(h: *mut c_void, ms: u32) -> u32;
        fn GetExitCodeProcess(h: *mut c_void, code: *mut u32) -> i32;
        fn CloseHandle(h: *mut c_void) -> i32;
        fn GetLastError() -> u32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
    }

    const CERT_NAME_SIMPLE_DISPLAY_TYPE: u32 = 4;
    const CERT_NAME_ATTR_TYPE: u32 = 3;

    fn cert_name(cert: *const c_void, kind: u32, para: *const c_void) -> String {
        let mut buf = [0u16; 512];
        // SAFETY: cert is a CERT_CONTEXT from the trust provider's chain, alive until the state is closed.
        let n = unsafe { CertGetNameStringW(cert, kind, 0, para, buf.as_mut_ptr(), buf.len() as u32) };
        String::from_utf16_lossy(&buf[..(n as usize).saturating_sub(1)])
    }

    pub fn signer(path: &Path) -> Result<Signer, String> {
        let p = wide(path.as_os_str());
        let mut file = WintrustFileInfo {
            cb: std::mem::size_of::<WintrustFileInfo>() as u32,
            path: p.as_ptr(),
            file: std::ptr::null_mut(),
            known_subject: std::ptr::null_mut(),
        };
        let mut data = WintrustData {
            cb: std::mem::size_of::<WintrustData>() as u32,
            policy_callback: std::ptr::null_mut(),
            sip_client: std::ptr::null_mut(),
            ui_choice: 2,         // WTD_UI_NONE
            revocation_checks: 0, // WTD_REVOKE_NONE
            union_choice: 1,      // WTD_CHOICE_FILE
            file: &mut file,
            state_action: 1, // WTD_STATEACTION_VERIFY
            state: std::ptr::null_mut(),
            url_reference: std::ptr::null_mut(),
            prov_flags: 0x1000, // WTD_CACHE_ONLY_URL_RETRIEVAL: no network
            ui_context: 0,
            signature_settings: std::ptr::null_mut(),
        };
        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        // SAFETY: the structures above live through both calls; the state is closed below.
        let rc = unsafe { WinVerifyTrust(-1isize as *mut c_void, &mut action, &mut data as *mut _ as *mut c_void) };
        let result = (|| {
            if rc != 0 {
                return Err(format!("its signature is not valid (WinVerifyTrust 0x{:08X})", rc as u32));
            }
            // SAFETY: a verified state has provider data with at least one signer and its chain.
            unsafe {
                let prov = WTHelperProvDataFromStateData(data.state);
                let sg =
                    if prov.is_null() { std::ptr::null_mut() } else { WTHelperGetProvSignerFromChain(prov, 0, 0, 0) };
                if sg.is_null() || (*sg).cert_count == 0 || (*sg).certs.is_null() {
                    return Err("its signer cannot be read".into());
                }
                // CRYPT_PROVIDER_CERT is longer than the two fields read here: Windows hands each one out.
                let cert = |i: u32| {
                    let c = WTHelperGetProvCertFromChain(sg, i);
                    if c.is_null() {
                        std::ptr::null()
                    } else {
                        (*c).cert
                    }
                };
                let (leaf, root) = (cert(0), cert((*sg).cert_count - 1));
                if leaf.is_null() || root.is_null() {
                    return Err("its certificates cannot be read".into());
                }
                let org_oid = b"2.5.4.10\0";
                Ok(Signer {
                    name: cert_name(leaf, CERT_NAME_SIMPLE_DISPLAY_TYPE, std::ptr::null()),
                    org: cert_name(leaf, CERT_NAME_ATTR_TYPE, org_oid.as_ptr() as *const c_void),
                    root: cert_name(root, CERT_NAME_SIMPLE_DISPLAY_TYPE, std::ptr::null()),
                })
            }
        })();
        data.state_action = 2; // WTD_STATEACTION_CLOSE
                               // SAFETY: closes the state opened above.
        unsafe { WinVerifyTrust(-1isize as *mut c_void, &mut action, &mut data as *mut _ as *mut c_void) };
        result
    }

    pub fn file_version(path: &Path) -> Option<[u16; 4]> {
        let p = wide(path.as_os_str());
        let mut h = 0u32;
        // SAFETY: plain Win32 calls on a buffer of the size Windows asked for.
        unsafe {
            let n = GetFileVersionInfoSizeW(p.as_ptr(), &mut h);
            if n == 0 {
                return None;
            }
            let mut buf = vec![0u8; n as usize];
            if GetFileVersionInfoW(p.as_ptr(), 0, n, buf.as_mut_ptr() as *mut c_void) == 0 {
                return None;
            }
            let root = [b'\\' as u16, 0];
            let (mut out, mut len) = (std::ptr::null_mut(), 0u32);
            if VerQueryValueW(buf.as_ptr() as *const c_void, root.as_ptr(), &mut out, &mut len) == 0 || len < 52 {
                return None;
            }
            let f = std::slice::from_raw_parts(out as *const u32, 13);
            if f[0] != 0xFEEF04BD {
                return None;
            }
            let (ms, ls) = (f[2], f[3]);
            Some([(ms >> 16) as u16, ms as u16, (ls >> 16) as u16, ls as u16])
        }
    }

    /// Starts `exe` and waits. A program that needs elevation goes through ShellExecuteEx, so Windows shows its
    /// permission prompt; a refused prompt is `Ran::Refused`.
    pub fn run_wait(exe: &Path, args: &str) -> Result<Ran, String> {
        let f = wide(exe.as_os_str());
        let a = wide(std::ffi::OsStr::new(args));
        let mut info = ShellExecuteInfo {
            cb: std::mem::size_of::<ShellExecuteInfo>() as u32,
            mask: 0x40 | 0x100 | 0x400, // SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI
            hwnd: std::ptr::null_mut(),
            verb: std::ptr::null(),
            file: f.as_ptr(),
            params: a.as_ptr(),
            dir: std::ptr::null(),
            show: 0, // SW_HIDE
            inst_app: std::ptr::null_mut(),
            id_list: std::ptr::null_mut(),
            class: std::ptr::null(),
            hkey_class: std::ptr::null_mut(),
            hot_key: 0,
            icon: std::ptr::null_mut(),
            process: std::ptr::null_mut(),
        };
        // SAFETY: the strings live through the call; the process handle is closed below.
        unsafe {
            if ShellExecuteExW(&mut info) == 0 || info.process.is_null() {
                let e = GetLastError();
                return if e == 1223 { Ok(Ran::Refused) } else { Err(format!("could not start it (error {e})")) };
            }
            WaitForSingleObject(info.process, u32::MAX);
            let mut code = 1u32;
            GetExitCodeProcess(info.process, &mut code);
            CloseHandle(info.process);
            Ok(Ran::Exit(code))
        }
    }

    /// Waits until the process `pid` is gone (or `ms` passed).
    pub fn wait_pid(pid: u32, ms: u32) {
        // SAFETY: SYNCHRONIZE access only; the handle is closed.
        unsafe {
            let h = OpenProcess(0x0010_0000, 0, pid);
            if !h.is_null() {
                WaitForSingleObject(h, ms);
                CloseHandle(h);
            }
        }
    }

    /// A .lnk at `lnk` that starts `target` from `dir`, with the target's icon.
    pub fn shortcut(lnk: &Path, target: &Path, dir: &Path, description: &str) -> Result<(), String> {
        use windows::core::{Interface, HSTRING};
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
        };
        use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
        if let Some(p) = lnk.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        // SAFETY: COM on this thread (S_FALSE when already initialised is fine); the interfaces drop themselves.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?;
            link.SetPath(&HSTRING::from(target.as_os_str())).map_err(|e| e.to_string())?;
            link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str())).map_err(|e| e.to_string())?;
            link.SetIconLocation(&HSTRING::from(target.as_os_str()), 0).map_err(|e| e.to_string())?;
            link.SetDescription(&HSTRING::from(description)).map_err(|e| e.to_string())?;
            let file: IPersistFile = link.cast().map_err(|e| e.to_string())?;
            file.Save(&HSTRING::from(lnk.as_os_str()), true).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub enum Answer {
        Yes,
        No,
        Cancel,
    }

    /// A message box: `kind` 0 = OK, 1 = Yes/No, 2 = Yes/No/Cancel. `warn`: the warning icon.
    pub fn ask(title: &str, text: &str, kind: u32, warn: bool) -> Answer {
        use windows::core::HSTRING;
        use windows::Win32::UI::WindowsAndMessaging::{
            MessageBoxW, IDNO, IDYES, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MB_YESNO,
            MB_YESNOCANCEL,
        };
        let style = match kind {
            1 => MB_YESNO,
            2 => MB_YESNOCANCEL,
            _ => MB_OK,
        } | if warn { MB_ICONWARNING } else { MB_ICONINFORMATION }
            | MB_SETFOREGROUND;
        // SAFETY: a modal box without an owner.
        let r = unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(title), style) };
        if r == IDYES {
            Answer::Yes
        } else if r == IDNO {
            Answer::No
        } else {
            Answer::Cancel
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::{Ran, Signer};
    use std::path::Path;
    const NO: &str = "TvC Ember Setup runs on Windows only";
    pub fn signer(_: &Path) -> Result<Signer, String> {
        Err(NO.into())
    }
    pub fn file_version(_: &Path) -> Option<[u16; 4]> {
        None
    }
    pub fn run_wait(_: &Path, _: &str) -> Result<Ran, String> {
        Err(NO.into())
    }
    pub fn wait_pid(_: u32, _: u32) {}
    pub fn shortcut(_: &Path, _: &Path, _: &Path, _: &str) -> Result<(), String> {
        Err(NO.into())
    }
    pub enum Answer {
        Yes,
        No,
        Cancel,
    }
    pub fn ask(_: &str, text: &str, _: u32, _: bool) -> Answer {
        eprintln!("{text}");
        Answer::Cancel
    }
}

pub use imp::{ask, file_version, run_wait, shortcut, signer, wait_pid, Answer};
