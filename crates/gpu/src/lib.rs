//! GPU discovery. Reports only what wgpu actually enumerates on this machine.

#[derive(Debug, Clone)]
pub struct AdapterSummary {
    pub name: String,
    pub backend: String,
    pub device_type: String,
    pub driver: String,
}

/// Enumerates every adapter wgpu can see across all native backends.
pub fn adapters() -> Vec<AdapterSummary> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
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
pub fn preferred_adapter() -> Option<AdapterSummary> {
    let list = adapters();
    let rank = |a: &AdapterSummary| match a.device_type.as_str() {
        "DiscreteGpu" => 0,
        "IntegratedGpu" => 1,
        "VirtualGpu" => 2,
        "Cpu" => 4,
        _ => 3,
    };
    list.into_iter().min_by_key(rank)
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
