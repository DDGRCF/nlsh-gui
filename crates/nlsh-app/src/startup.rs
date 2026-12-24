//! 仅在桌面进程启动、创建日志和运行时线程之前执行。
use std::{env, fs, path::Path};

fn intel_display() -> bool {
    let Ok(devices) = fs::read_dir("/sys/class/drm") else {
        return false;
    };
    devices.flatten().any(|entry| {
        let name = entry.file_name();
        let Some(node) = name.to_str().filter(|s| s.starts_with("renderD")) else {
            return false;
        };
        let device = entry.path().join("device");
        fs::read_to_string(device.join("boot_vga")).is_ok_and(|s| s.trim() == "1")
            && fs::read_to_string(device.join("vendor")).is_ok_and(|s| s.trim() == "0x8086")
            && fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(Path::new("/dev/dri").join(node))
                .is_ok()
    })
}

pub fn configure() {
    // Vulkan 枚举所有 ICD 时会同时映射独显编译器和软渲染 LLVM。
    // 尊重驱动选择及 PRIME 配置。没有 Intel 主显示设备时走原有枚举路径。
    let overrides = [
        "VK_DRIVER_FILES",
        "VK_ICD_FILENAMES",
        "VK_ADD_DRIVER_FILES",
        "VK_LOADER_DRIVERS_SELECT",
        "VK_LOADER_DRIVERS_DISABLE",
        "VK_LOADER_DRIVERS_ALLOW",
        "DRI_PRIME",
        "__NV_PRIME_RENDER_OFFLOAD",
        "MESA_VK_DEVICE_SELECT",
    ];
    if overrides.iter().all(|k| env::var_os(k).is_none())
        && Path::new("/usr/share/vulkan/icd.d/intel_icd.x86_64.json").is_file()
        && intel_display()
    {
        env::set_var("VK_LOADER_DRIVERS_SELECT", "intel_icd*,intel_hasvk_icd*");
        crate::terminal::pty::GUI_DRIVER_FILTER.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    #[cfg(target_env = "gnu")]
    if env::var_os("MALLOC_MMAP_THRESHOLD_").is_none() && env::var_os("GLIBC_TUNABLES").is_none() {
        // 让临时大块分配可以独立归还系统，避免初始化后压在堆底。
        // SAFETY: glibc mallopt 只接收整数，尚未启动工作线程。
        unsafe {
            libc::mallopt(libc::M_MMAP_THRESHOLD, 128 * 1024);
        }
    }
    crate::remote::init_control_dir();
}
