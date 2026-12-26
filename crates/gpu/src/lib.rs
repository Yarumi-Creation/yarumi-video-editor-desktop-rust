//! GPU discovery. Reports only what wgpu actually enumerates on this machine.

#[derive(Debug, Clone)]
pub struct AdapterSummary {
    pub name: String,
    pub backend: String,
    pub device_type: String,
    pub driver: String,
}

/// A wgpu instance for work without a window. Not OpenGL on Windows: Vulkan and Direct3D 12 are always there,
/// and creating OpenGL contexts on worker threads can hang NVIDIA's driver while a message box is open.
pub fn instance() -> wgpu::Instance {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
    if cfg!(windows) {
        desc.backends.remove(wgpu::Backends::GL);
    }
    wgpu::Instance::new(desc)
}

/// The adapter to draw with. On Windows Direct3D 12 comes before Vulkan: while several Vulkan devices are at work
/// (preview and export), NVIDIA's driver 581.57 now and then loses what was drawn into a new texture, which gave
/// black layers in about 2 % of frames; Direct3D 12 gave none. `WGPU_BACKEND` still decides when it is set.
pub fn adapter() -> Result<wgpu::Adapter, wgpu::RequestAdapterError> {
    let request = |instance: wgpu::Instance| {
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
    };
    if cfg!(windows) && std::env::var_os("WGPU_BACKEND").is_none() {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        desc.backends = wgpu::Backends::DX12;
        let real = |a: &wgpu::Adapter| a.get_info().device_type != wgpu::DeviceType::Cpu;
        if let Some(a) = request(wgpu::Instance::new(desc)).ok().filter(real) {
            return Ok(a);
        }
    }
    request(instance())
}

/// Enumerates every adapter wgpu can see across the native backends.
pub fn adapters() -> Vec<AdapterSummary> {
    let instance = instance();
    pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all()))
        .into_iter()
        .map(|a| {
            let i = a.get_info();
            AdapterSummary {
                name: i.name,
                backend: format!("{:?}", i.backend),
                device_type: format!("{:?}", i.device_type),
                driver: [i.driver, i.driver_info]
                    .iter()
                    .filter(|s| !s.is_empty())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" "),
            }
        })
        .collect()
}

/// The adapter wgpu would pick for high-performance work, if any.
pub fn preferred(list: &[AdapterSummary]) -> Option<&AdapterSummary> {
    let rank = |a: &AdapterSummary| match a.device_type.as_str() {
        "DiscreteGpu" => 0,
        "IntegratedGpu" => 1,
        "VirtualGpu" => 2,
        "Cpu" => 4,
        _ => 3,
    };
    // Direct3D 12 first among equals, as in `adapter`.
    list.iter().min_by_key(|a| (rank(a), a.backend != "Dx12"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn enumeration_does_not_panic() {
        // Hardware-dependent: CI runners may have zero adapters, which is a valid result.
        let list = super::adapters();
        eprintln!("wgpu adapters: {list:#?}");
    }
}
