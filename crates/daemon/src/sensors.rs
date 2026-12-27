use libloading::{Library, Symbol};
use std::ffi::{c_int, c_uint, c_void};
use std::fs;
use std::path::{Path, PathBuf};

const GPU_RUNTIME_STATUS_PATH: &str = "/sys/bus/pci/devices/0000:01:00.0/power/runtime_status";
const NVML_SUCCESS: c_int = 0;
const NVML_TEMPERATURE_GPU: c_uint = 0;

pub struct CpuSensor {
    package_input: Option<PathBuf>,
    fallback_inputs: Vec<PathBuf>,
}

impl CpuSensor {
    pub fn new() -> Self {
        let mut s = Self {
            package_input: None,
            fallback_inputs: Vec::new(),
        };
        s.rescan();
        s
    }

    pub fn rescan(&mut self) {
        self.package_input = None;
        self.fallback_inputs.clear();

        let Ok(entries) = fs::read_dir("/sys/class/hwmon") else {
            return;
        };

        for entry in entries.flatten() {
            let path = entry.path();
            let name = fs::read_to_string(path.join("name"))
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            if name != "coretemp" {
                continue;
            }

            let Ok(files) = fs::read_dir(&path) else {
                continue;
            };
            for file in files.flatten() {
                let fname = file.file_name();
                let fname_str = fname.to_string_lossy();
                if !(fname_str.starts_with("temp") && fname_str.ends_with("_input")) {
                    continue;
                }
                let input_path = file.path();
                let label_name = fname_str.replace("_input", "_label");
                if let Ok(label) = fs::read_to_string(path.join(label_name)) {
                    if label.trim().starts_with("Package id 0") {
                        self.package_input = Some(input_path.clone());
                    }
                }
                self.fallback_inputs.push(input_path);
            }
            break;
        }
        self.fallback_inputs.sort();
    }

    pub fn read_temp_c(&mut self) -> Option<f32> {
        if let Some(ref p) = self.package_input {
            if let Some(t) = read_hwmon_temp_c(p) {
                return Some(t);
            }
        }
        let mut max_temp: Option<f32> = None;
        for p in &self.fallback_inputs {
            if let Some(t) = read_hwmon_temp_c(p) {
                max_temp = Some(max_temp.map_or(t, |m| m.max(t)));
            }
        }
        if max_temp.is_some() {
            return max_temp;
        }

        // hwmon index can change; try one rescan
        self.rescan();
        if let Some(ref p) = self.package_input {
            if let Some(t) = read_hwmon_temp_c(p) {
                return Some(t);
            }
        }
        for p in &self.fallback_inputs {
            if let Some(t) = read_hwmon_temp_c(p) {
                max_temp = Some(max_temp.map_or(t, |m| m.max(t)));
            }
        }
        max_temp
    }
}

fn read_hwmon_temp_c(path: &Path) -> Option<f32> {
    let raw = fs::read_to_string(path).ok()?;
    let milli: f32 = raw.trim().parse().ok()?;
    if milli <= 0.0 || milli > 150_000.0 {
        return None;
    }
    Some(milli / 1000.0)
}

type NvmlInitFn = unsafe extern "C" fn() -> c_int;
type NvmlShutdownFn = unsafe extern "C" fn() -> c_int;
type NvmlGetHandleFn = unsafe extern "C" fn(c_uint, *mut *mut c_void) -> c_int;
type NvmlGetTempFn = unsafe extern "C" fn(*mut c_void, c_uint, *mut c_uint) -> c_int;

pub struct GpuSensor {
    lib: Option<Library>,
    handle: *mut c_void,
    shutdown_fn: Option<NvmlShutdownFn>,
    get_temp_fn: Option<NvmlGetTempFn>,
    get_handle_fn: Option<NvmlGetHandleFn>,
    runtime_status_path: PathBuf,
}

// Safety: GpuSensor is only accessed from the single-threaded daemon loop.
unsafe impl Send for GpuSensor {}

impl GpuSensor {
    pub fn new() -> Self {
        let mut s = Self {
            lib: None,
            handle: std::ptr::null_mut(),
            shutdown_fn: None,
            get_temp_fn: None,
            get_handle_fn: None,
            runtime_status_path: PathBuf::from(GPU_RUNTIME_STATUS_PATH),
        };
        if let Err(e) = s.try_init() {
            eprintln!("nitro-fan-daemon: NVML unavailable ({e}), GPU temp monitoring disabled");
        }
        s
    }

    fn try_init(&mut self) -> Result<(), String> {
        let lib = unsafe {
            Library::new("libnvidia-ml.so.1")
                .or_else(|_| Library::new("/usr/lib64/libnvidia-ml.so.1"))
                .or_else(|_| Library::new("libnvidia-ml.so"))
                .map_err(|e| format!("dlopen failed: {e}"))?
        };

        let init: Symbol<NvmlInitFn> =
            unsafe { lib.get(b"nvmlInit_v2\0") }.map_err(|e| format!("nvmlInit_v2: {e}"))?;
        let shutdown: Symbol<NvmlShutdownFn> =
            unsafe { lib.get(b"nvmlShutdown\0") }.map_err(|e| format!("nvmlShutdown: {e}"))?;
        let get_handle: Symbol<NvmlGetHandleFn> =
            unsafe { lib.get(b"nvmlDeviceGetHandleByIndex_v2\0") }
                .map_err(|e| format!("nvmlDeviceGetHandleByIndex_v2: {e}"))?;
        let get_temp: Symbol<NvmlGetTempFn> = unsafe { lib.get(b"nvmlDeviceGetTemperature\0") }
            .map_err(|e| format!("nvmlDeviceGetTemperature: {e}"))?;

        let init_fn = *init;
        let shutdown_fn = *shutdown;
        let get_handle_fn = *get_handle;
        let get_temp_fn = *get_temp;

        let rc = unsafe { init_fn() };
        if rc != NVML_SUCCESS {
            return Err(format!("nvmlInit_v2 returned code {rc}"));
        }

        let mut handle: *mut c_void = std::ptr::null_mut();
        let rc_h = unsafe { get_handle_fn(0, &mut handle) };
        if rc_h != NVML_SUCCESS || handle.is_null() {
            // Keep library loaded so we can acquire handle once GPU wakes up
            eprintln!("nitro-fan-daemon: NVML init ok, device 0 handle pending (code {rc_h})");
        }

        self.shutdown_fn = Some(shutdown_fn);
        self.get_handle_fn = Some(get_handle_fn);
        self.get_temp_fn = Some(get_temp_fn);
        self.handle = handle;
        self.lib = Some(lib);
        Ok(())
    }

    fn is_runtime_suspended(&self) -> bool {
        if let Ok(status) = fs::read_to_string(&self.runtime_status_path) {
            return status.trim() == "suspended";
        }
        false
    }

    pub fn read_temp_c(&mut self) -> Option<f32> {
        if self.is_runtime_suspended() {
            return None;
        }
        let get_temp = self.get_temp_fn?;
        if self.handle.is_null() {
            let get_handle = self.get_handle_fn?;
            let mut h: *mut c_void = std::ptr::null_mut();
            let rc = unsafe { get_handle(0, &mut h) };
            if rc != NVML_SUCCESS || h.is_null() {
                return None;
            }
            self.handle = h;
        }

        let mut temp: c_uint = 0;
        let rc = unsafe { get_temp(self.handle, NVML_TEMPERATURE_GPU, &mut temp) };
        if rc == NVML_SUCCESS && temp > 0 && temp < 130 {
            Some(temp as f32)
        } else {
            None
        }
    }
}

impl Drop for GpuSensor {
    fn drop(&mut self) {
        if let Some(shutdown) = self.shutdown_fn {
            unsafe {
                let _ = shutdown();
            }
        }
    }
}
