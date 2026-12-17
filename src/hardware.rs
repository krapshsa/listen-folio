use crate::model::ModelKind;
use std::{
    ffi::{OsString, c_void},
    mem::size_of,
    num::NonZeroUsize,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    ptr::{self, NonNull},
    thread,
};
use windows_sys::Win32::System::SystemInformation::{
    GetSystemDirectoryW, GlobalMemoryStatusEx, MEMORYSTATUSEX,
};

const GIB: u64 = 1024 * 1024 * 1024;
const DISCRETE_VRAM_THRESHOLD: u64 = 512 * 1024 * 1024;
const TRANSCRIBE2_VRAM_BYTES: u64 = 3_500_000_000;
const TRANSCRIBE2_CPU_RAM_BYTES: u64 = 15 * GIB;
const TRANSCRIBE2_CPU_THREADS: usize = 8;

const MICROSOFT_VENDOR_ID: u32 = 0x1414;
const DXGI_ADAPTER_FLAG_SOFTWARE: u32 = 2;
const DXGI_ERROR_NOT_FOUND: i32 = 0x887A_0002_u32 as i32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gpu {
    pub name: String,
    pub vram_bytes: u64,
    pub shared_memory_bytes: u64,
    pub discrete: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hardware {
    pub ram_bytes: u64,
    pub cpu_threads: usize,
    pub gpu: Option<Gpu>,
}

impl Hardware {
    pub fn detect() -> Self {
        let ram_bytes = detect_total_ram();
        let cpu_threads = thread::available_parallelism()
            .map(NonZeroUsize::get)
            .unwrap_or(1);
        let gpu = detect_gpu();
        let hardware = Self {
            ram_bytes,
            cpu_threads,
            gpu,
        };
        log::info!(target: "App", "Hardware detected: {}", hardware.summary());
        hardware
    }

    pub fn vulkan_supported(&self) -> bool {
        cfg!(target_arch = "x86_64")
            && self.gpu.as_ref().is_some_and(|gpu| gpu.discrete)
            && vulkan_runtime_installed()
    }

    pub fn recommended_model(&self, gpu_available: bool) -> ModelKind {
        if gpu_available
            && let Some(gpu) = &self.gpu
            && gpu.discrete
            && gpu.vram_bytes >= TRANSCRIBE2_VRAM_BYTES
        {
            return ModelKind::Transcribe2;
        }
        if self.ram_bytes >= TRANSCRIBE2_CPU_RAM_BYTES
            && self.cpu_threads >= TRANSCRIBE2_CPU_THREADS
        {
            ModelKind::Transcribe2
        } else {
            ModelKind::Transcribe2Nano
        }
    }

    pub fn may_be_slow(&self, model: ModelKind, gpu_available: bool) -> bool {
        let recommended = self.recommended_model(gpu_available);
        model.rank() > recommended.rank()
    }

    pub fn summary(&self) -> String {
        if let Some(gpu) = &self.gpu {
            if gpu.discrete {
                format!("{} · {} GB VRAM", gpu.name, round_gib(gpu.vram_bytes))
            } else {
                gpu.name.clone()
            }
        } else if self.ram_bytes > 0 {
            format!("CPU · {} GB RAM", round_gib(self.ram_bytes))
        } else {
            format!("CPU · {} threads", self.cpu_threads)
        }
    }
}

fn round_gib(bytes: u64) -> u64 {
    ((bytes as f64) / (GIB as f64)).round().max(1.0) as u64
}

fn vulkan_runtime_installed() -> bool {
    let mut buffer = [0u16; 1024];
    // SAFETY: `buffer` is writable and its length is passed in UTF-16 code units.
    let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    length > 0
        && length < buffer.len()
        && PathBuf::from(OsString::from_wide(&buffer[..length]))
            .join("vulkan-1.dll")
            .is_file()
}

fn detect_total_ram() -> u64 {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `status` is valid and `dwLength` matches `size_of::<MEMORYSTATUSEX>()`.
    if unsafe { GlobalMemoryStatusEx(&mut status) } != 0 {
        status.ullTotalPhys
    } else {
        0
    }
}

#[repr(C)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[repr(C)]
struct DxgiAdapterDesc1 {
    description: [u16; 128],
    vendor_id: u32,
    device_id: u32,
    sub_sys_id: u32,
    revision: u32,
    dedicated_video_memory: usize,
    dedicated_system_memory: usize,
    shared_system_memory: usize,
    adapter_luid: [u32; 2],
    flags: u32,
}

const IID_IDXGI_FACTORY1: Guid = Guid {
    data1: 0x770a_ae78,
    data2: 0xf26f,
    data3: 0x4dba,
    data4: [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87],
};

#[link(name = "dxgi")]
unsafe extern "system" {
    fn CreateDXGIFactory1(riid: *const Guid, factory: *mut *mut c_void) -> i32;
}

struct ComPtr(NonNull<c_void>);

impl ComPtr {
    unsafe fn vtable_entry(&self, index: usize) -> *const c_void {
        // SAFETY: Valid COM objects start with a pointer to their vtable array, and callers pass
        // a valid method slot index for the queried interface.
        let vtable = unsafe { *(self.0.as_ptr() as *const *const *const c_void) };
        // SAFETY: `index` is within the queried COM interface vtable.
        unsafe { *vtable.add(index) }
    }
}

impl Drop for ComPtr {
    fn drop(&mut self) {
        // SAFETY: `IUnknown::Release` is always vtable slot 2 with signature `fn(*mut c_void) -> u32`.
        let release: unsafe extern "system" fn(*mut c_void) -> u32 =
            unsafe { std::mem::transmute(self.vtable_entry(2)) };
        // SAFETY: `self.0` owns one live COM reference count.
        unsafe { release(self.0.as_ptr()) };
    }
}

fn detect_gpu() -> Option<Gpu> {
    let mut raw_factory = ptr::null_mut();
    // SAFETY: `IID_IDXGI_FACTORY1` matches `IDXGIFactory1` and `raw_factory` is writable.
    if unsafe { CreateDXGIFactory1(&IID_IDXGI_FACTORY1, &mut raw_factory) } < 0 {
        return None;
    }
    let factory = ComPtr(NonNull::new(raw_factory)?);
    // SAFETY: `IDXGIFactory1::EnumAdapters1` is vtable slot 12 on `IDXGIFactory1`.
    let enum_adapters1: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
        unsafe { std::mem::transmute(factory.vtable_entry(12)) };

    let mut best: Option<Gpu> = None;
    for index in 0..16 {
        let mut raw_adapter = ptr::null_mut();
        // SAFETY: `factory` is a live `IDXGIFactory1` and `raw_adapter` is writable.
        let hr = unsafe { enum_adapters1(factory.0.as_ptr(), index, &mut raw_adapter) };
        if hr == DXGI_ERROR_NOT_FOUND || hr < 0 {
            break;
        }
        let Some(adapter) = NonNull::new(raw_adapter).map(ComPtr) else {
            continue;
        };
        if let Some(gpu) = read_hardware_adapter(&adapter)
            && best
                .as_ref()
                .is_none_or(|current| gpu_rank(&gpu) > gpu_rank(current))
        {
            best = Some(gpu);
        }
    }
    best
}

fn gpu_rank(gpu: &Gpu) -> (bool, u64, u64) {
    (gpu.discrete, gpu.vram_bytes, gpu.shared_memory_bytes)
}

fn read_hardware_adapter(adapter: &ComPtr) -> Option<Gpu> {
    // SAFETY: `IDXGIAdapter1::GetDesc1` is vtable slot 10 on `IDXGIAdapter1`.
    let get_desc1: unsafe extern "system" fn(*mut c_void, *mut DxgiAdapterDesc1) -> i32 =
        unsafe { std::mem::transmute(adapter.vtable_entry(10)) };
    // SAFETY: `DxgiAdapterDesc1` is a `#[repr(C)]` POD struct of primitive integers and arrays.
    let mut desc = unsafe { std::mem::zeroed::<DxgiAdapterDesc1>() };
    // SAFETY: `adapter` is a live `IDXGIAdapter1` and `desc` is writable.
    if unsafe { get_desc1(adapter.0.as_ptr(), &mut desc) } < 0 {
        return None;
    }
    if desc.vendor_id == MICROSOFT_VENDOR_ID || (desc.flags & DXGI_ADAPTER_FLAG_SOFTWARE) != 0 {
        return None;
    }
    let end = desc
        .description
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(desc.description.len());
    let name = OsString::from_wide(&desc.description[..end])
        .to_string_lossy()
        .trim()
        .to_owned();
    let vram_bytes = desc.dedicated_video_memory as u64;
    let shared_memory_bytes = desc.shared_system_memory as u64;
    let discrete = vram_bytes >= DISCRETE_VRAM_THRESHOLD;
    (!name.is_empty() && (vram_bytes > 0 || shared_memory_bytes > 0)).then_some(Gpu {
        name,
        vram_bytes,
        shared_memory_bytes,
        discrete,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recommends_transcribe2_for_discrete_gpu_or_capable_cpu() {
        let gpu_4gb = Hardware {
            ram_bytes: 8 * GIB,
            cpu_threads: 4,
            gpu: Some(Gpu {
                name: "AMD Radeon RX 6500 XT".into(),
                vram_bytes: 4_000_000_000,
                shared_memory_bytes: 4 * GIB,
                discrete: true,
            }),
        };
        assert_eq!(gpu_4gb.recommended_model(true), ModelKind::Transcribe2);
        assert!(!gpu_4gb.may_be_slow(ModelKind::Transcribe2, true));

        let desktop_cpu = Hardware {
            ram_bytes: 16 * GIB,
            cpu_threads: 8,
            gpu: None,
        };
        assert_eq!(desktop_cpu.recommended_model(false), ModelKind::Transcribe2);
    }

    #[test]
    fn recommends_nano_for_low_memory_or_igpu_laptop() {
        let laptop = Hardware {
            ram_bytes: 8 * GIB,
            cpu_threads: 4,
            gpu: Some(Gpu {
                name: "Intel(R) UHD Graphics 770".into(),
                vram_bytes: 128 * 1024 * 1024,
                shared_memory_bytes: 8 * GIB,
                discrete: false,
            }),
        };
        assert_eq!(laptop.recommended_model(false), ModelKind::Transcribe2Nano);
        assert!(laptop.may_be_slow(ModelKind::Transcribe2, false));
        assert!(!laptop.may_be_slow(ModelKind::Transcribe2Nano, false));
    }

    #[test]
    fn ranks_discrete_gpu_above_integrated_gpu() {
        let discrete = Gpu {
            name: "NVIDIA GeForce RTX 4080".into(),
            vram_bytes: 16 * GIB,
            shared_memory_bytes: 16 * GIB,
            discrete: true,
        };
        let integrated = Gpu {
            name: "Intel(R) UHD Graphics 770".into(),
            vram_bytes: 128 * 1024 * 1024,
            shared_memory_bytes: 32 * GIB,
            discrete: false,
        };
        assert!(gpu_rank(&discrete) > gpu_rank(&integrated));
    }

    #[test]
    fn detects_live_host_hardware() {
        let hardware = Hardware::detect();
        assert!(hardware.ram_bytes > 0);
        assert!(hardware.cpu_threads > 0);
    }
}
