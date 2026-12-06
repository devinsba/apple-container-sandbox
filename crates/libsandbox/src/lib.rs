//! C ABI over everything the `sandbox` CLI does. See include/sandbox.h.
//! Conventions: functions returning `int` give 0 on success and -1 on failure (`sandbox_run` returns the
//! guest's exit code, -1 on failure); functions returning `char*` give NULL on failure and a string
//! the caller frees with `sandbox_string_free`. After a failure `sandbox_last_error()` describes it (per thread).
use sandbox_core::{gateway, run, state};
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};

thread_local!(static LAST_ERROR: RefCell<Option<CString>> = const { RefCell::new(None) });

fn fail(e: impl std::fmt::Display) {
    let msg = CString::new(e.to_string().replace('\0', " ")).unwrap_or_default();
    LAST_ERROR.with(|l| *l.borrow_mut() = Some(msg));
}

/// Runs `f`, turning errors and panics into the C conventions above.
fn guard<T>(bad: T, f: impl FnOnce() -> anyhow::Result<T>) -> T {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => {
            fail(format!("{e:#}"));
            bad
        }
        Err(_) => {
            fail("internal panic");
            bad
        }
    }
}

fn str_arg<'a>(p: *const c_char) -> anyhow::Result<&'a str> {
    anyhow::ensure!(!p.is_null(), "null argument");
    // SAFETY: caller passes a NUL-terminated string (documented in sandbox.h).
    Ok(unsafe { CStr::from_ptr(p) }.to_str()?)
}

fn out_str(s: String) -> anyhow::Result<*mut c_char> {
    Ok(CString::new(s)?.into_raw())
}

fn block_on<F: std::future::Future>(f: F) -> F::Output {
    tokio::runtime::Runtime::new().expect("tokio runtime").block_on(f)
}

#[no_mangle]
pub extern "C" fn sandbox_last_error() -> *const c_char {
    LAST_ERROR.with(|l| l.borrow().as_ref().map_or(std::ptr::null(), |c| c.as_ptr()))
}

/// # Safety
/// `s` must come from a libsandbox function returning `char*` (or be NULL), and be freed once.
#[no_mangle]
pub unsafe extern "C" fn sandbox_string_free(s: *mut c_char) {
    if !s.is_null() {
        drop(CString::from_raw(s));
    }
}

#[no_mangle]
pub extern "C" fn sandbox_version() -> *const c_char {
    concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr().cast()
}

/// Run a sandbox from a sandbox.toml; blocks until it exits and returns the guest's exit code.
#[no_mangle]
pub extern "C" fn sandbox_run(config_path: *const c_char) -> c_int {
    guard(-1, || {
        let p = str_arg(config_path)?;
        block_on(run::run(p.as_ref()))
    })
}

/// The `container` commands `sandbox_run` would execute, as text.
#[no_mangle]
pub extern "C" fn sandbox_dry_run(config_path: *const c_char) -> *mut c_char {
    guard(std::ptr::null_mut(), || out_str(run::dry_run(str_arg(config_path)?.as_ref())?))
}

/// Validate a config file (parse, merge its template, check credentials/allowlist rules).
#[no_mangle]
pub extern "C" fn sandbox_config_check(config_path: *const c_char) -> c_int {
    guard(-1, || {
        sandbox_config::Config::load(str_arg(config_path)?.as_ref())?;
        Ok(0)
    })
}

/// Running sandboxes as a JSON array of {name,pid,image,proxy,started,ip,ports}.
#[no_mangle]
pub extern "C" fn sandbox_ls() -> *mut c_char {
    guard(std::ptr::null_mut(), || out_str(serde_json::to_string(&state::list())?))
}

#[no_mangle]
pub extern "C" fn sandbox_stop(name: *const c_char) -> c_int {
    guard(-1, || state::stop(str_arg(name)?).map(|_| 0))
}

/// Last `lines` lines of a sandbox's proxy event log, newline separated.
#[no_mangle]
pub extern "C" fn sandbox_log_tail(name: *const c_char, lines: c_uint) -> *mut c_char {
    guard(std::ptr::null_mut(), || out_str(state::log_tail(str_arg(name)?, lines as usize).join("\n")))
}

/// Templates as "name<TAB>image" lines.
#[no_mangle]
pub extern "C" fn sandbox_template_list() -> *mut c_char {
    guard(std::ptr::null_mut(), || out_str(run::template_list()))
}

/// Build one template image, or all with "all".
#[no_mangle]
pub extern "C" fn sandbox_template_build(name: *const c_char) -> c_int {
    guard(-1, || run::template_build(str_arg(name)?).map(|_| 0))
}

/// Serve http://<name>.sandbox.svc/ in this process; blocks (and only returns on error).
#[no_mangle]
pub extern "C" fn sandbox_gateway_serve(port: u16) -> c_int {
    guard(-1, || block_on(gateway::serve(port)).map(|_| 0))
}

/// Install the launchd service and /etc/resolver entry (may show the macOS admin dialog).
#[no_mangle]
pub extern "C" fn sandbox_gateway_install() -> c_int {
    guard(-1, || gateway::install().map(|_| 0))
}

#[no_mangle]
pub extern "C" fn sandbox_gateway_uninstall() -> c_int {
    guard(-1, || gateway::uninstall().map(|_| 0))
}
