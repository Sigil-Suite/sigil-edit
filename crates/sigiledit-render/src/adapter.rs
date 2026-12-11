// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Choosing the adapter to render with (requirement 1.18).
//!
//! A GPU is preferred: discrete, then integrated, then virtual. Where there
//! is none, as on many remote desktops, a software adapter is used: WARP on
//! Windows, lavapipe on Linux. Where there is neither, the choice is
//! [`Selection::NoAdapter`], an answer and never a panic.
//!
//! [`select_adapter`] and [`adapter_order`] are pure: they choose from
//! [`AdapterCandidate`]s, plain data, so the rule is tested without a GPU.
//! [`AdapterCandidate::from_info`] turns wgpu's description of an adapter
//! into one.

/// What kind of device an adapter drives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AdapterKind {
    /// A GPU of its own.
    DiscreteGpu,
    /// A GPU sharing the CPU's package and memory.
    IntegratedGpu,
    /// A GPU of a virtual machine.
    VirtualGpu,
    /// A renderer on the CPU: WARP on Windows, lavapipe or llvmpipe on
    /// Linux.
    Software,
    /// A device wgpu cannot place. Not used.
    Other,
}

impl AdapterKind {
    /// Whether it is a GPU of any kind.
    pub fn is_gpu(self) -> bool {
        matches!(
            self,
            AdapterKind::DiscreteGpu | AdapterKind::IntegratedGpu | AdapterKind::VirtualGpu
        )
    }

    /// Its rank when a GPU is preferred: lower is better; `None` is never
    /// used.
    fn gpu_rank(self) -> Option<u8> {
        match self {
            AdapterKind::DiscreteGpu => Some(0),
            AdapterKind::IntegratedGpu => Some(1),
            AdapterKind::VirtualGpu => Some(2),
            AdapterKind::Software => Some(3),
            AdapterKind::Other => None,
        }
    }

    /// Its rank when the software adapter is asked for.
    fn software_rank(self) -> Option<u8> {
        (self == AdapterKind::Software).then_some(0)
    }
}

impl From<wgpu::DeviceType> for AdapterKind {
    fn from(device_type: wgpu::DeviceType) -> Self {
        match device_type {
            wgpu::DeviceType::DiscreteGpu => AdapterKind::DiscreteGpu,
            wgpu::DeviceType::IntegratedGpu => AdapterKind::IntegratedGpu,
            wgpu::DeviceType::VirtualGpu => AdapterKind::VirtualGpu,
            wgpu::DeviceType::Cpu => AdapterKind::Software,
            wgpu::DeviceType::Other => AdapterKind::Other,
        }
    }
}

/// One adapter the system offers, as plain data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdapterCandidate {
    /// The adapter's name, such as *Microsoft Basic Render Driver*.
    pub name: String,
    /// What it drives.
    pub kind: AdapterKind,
    /// The API it is reached through, such as *Vulkan* or *Dx12*.
    pub backend: String,
}

impl AdapterCandidate {
    /// The candidate wgpu's `info` describes.
    pub fn from_info(info: &wgpu::AdapterInfo) -> Self {
        AdapterCandidate {
            name: info.name.clone(),
            kind: info.device_type.into(),
            backend: format!("{:?}", info.backend),
        }
    }
}

/// Which adapter to ask for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AdapterPreference {
    /// The best GPU, else a software adapter.
    #[default]
    Gpu,
    /// A software adapter only: for tests that must give the same pixels
    /// on every machine.
    Software,
}

/// The adapter chosen: its index among the candidates, or none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection {
    /// The GPU at this index.
    Gpu(usize),
    /// The software adapter at this index.
    Software(usize),
    /// No usable adapter: no GPU and no software renderer.
    NoAdapter,
}

/// The adapter to render with, from `candidates`: see the module
/// documentation. Among adapters of one kind, the first listed is chosen.
pub fn select_adapter(candidates: &[AdapterCandidate], preference: AdapterPreference) -> Selection {
    match adapter_order(candidates, preference).first() {
        Some(&index) if candidates[index].kind.is_gpu() => Selection::Gpu(index),
        Some(&index) => Selection::Software(index),
        None => Selection::NoAdapter,
    }
}

/// Every usable adapter of `candidates`, best first, by index: the order to
/// try them in, should the first fail to give a device. Empty when none is
/// usable.
pub fn adapter_order(candidates: &[AdapterCandidate], preference: AdapterPreference) -> Vec<usize> {
    let rank = |kind: AdapterKind| match preference {
        AdapterPreference::Gpu => kind.gpu_rank(),
        AdapterPreference::Software => kind.software_rank(),
    };
    let mut order: Vec<(u8, usize)> = candidates
        .iter()
        .enumerate()
        .filter_map(|(index, candidate)| rank(candidate.kind).map(|rank| (rank, index)))
        .collect();
    // Stable: candidates of one rank keep the order they are listed in.
    order.sort_by_key(|&(rank, _)| rank);
    order.into_iter().map(|(_, index)| index).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(name: &str, kind: AdapterKind) -> AdapterCandidate {
        AdapterCandidate {
            name: name.into(),
            kind,
            backend: "Vulkan".into(),
        }
    }

    fn warp() -> AdapterCandidate {
        candidate("Microsoft Basic Render Driver", AdapterKind::Software)
    }

    fn discrete() -> AdapterCandidate {
        candidate("Radeon", AdapterKind::DiscreteGpu)
    }

    fn integrated() -> AdapterCandidate {
        candidate("Iris", AdapterKind::IntegratedGpu)
    }

    // @req-1.18: a GPU is preferred over the software adapter.
    #[test]
    fn a_gpu_is_preferred_over_the_software_adapter() {
        let candidates = [warp(), integrated()];
        assert_eq!(
            select_adapter(&candidates, AdapterPreference::Gpu),
            Selection::Gpu(1)
        );
    }

    #[test]
    fn a_discrete_gpu_beats_an_integrated_one() {
        let candidates = [integrated(), warp(), discrete()];
        assert_eq!(
            select_adapter(&candidates, AdapterPreference::Gpu),
            Selection::Gpu(2)
        );
        assert_eq!(
            adapter_order(&candidates, AdapterPreference::Gpu),
            [2, 0, 1]
        );
    }

    #[test]
    fn a_virtual_gpu_is_still_a_gpu() {
        let candidates = [warp(), candidate("virtio", AdapterKind::VirtualGpu)];
        assert_eq!(
            select_adapter(&candidates, AdapterPreference::Gpu),
            Selection::Gpu(1)
        );
    }

    // @req-1.18: with no GPU, as over remote desktop, the software adapter
    // is used.
    #[test]
    fn the_software_adapter_is_used_when_no_gpu_is_found() {
        let candidates = [candidate("unknown", AdapterKind::Other), warp()];
        assert_eq!(
            select_adapter(&candidates, AdapterPreference::Gpu),
            Selection::Software(1)
        );
    }

    #[test]
    fn asking_for_software_skips_the_gpus() {
        let candidates = [discrete(), warp()];
        assert_eq!(
            select_adapter(&candidates, AdapterPreference::Software),
            Selection::Software(1)
        );
        assert_eq!(
            select_adapter(&[discrete()], AdapterPreference::Software),
            Selection::NoAdapter
        );
    }

    // @req-1.18: neither a GPU nor a software adapter is a clear answer.
    #[test]
    fn no_adapter_when_there_is_neither_a_gpu_nor_a_software_adapter() {
        for preference in [AdapterPreference::Gpu, AdapterPreference::Software] {
            assert_eq!(select_adapter(&[], preference), Selection::NoAdapter);
            assert_eq!(
                select_adapter(&[candidate("unknown", AdapterKind::Other)], preference),
                Selection::NoAdapter
            );
            assert!(adapter_order(&[], preference).is_empty());
        }
    }

    #[test]
    fn the_order_of_the_list_does_not_change_the_kind_chosen() {
        let candidates = [warp(), integrated(), discrete()];
        let mut orders = vec![
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ];
        for order in orders.drain(..) {
            let listed: Vec<_> = order.iter().map(|&i| candidates[i].clone()).collect();
            let chosen = match select_adapter(&listed, AdapterPreference::Gpu) {
                Selection::Gpu(index) | Selection::Software(index) => listed[index].kind,
                Selection::NoAdapter => panic!("an adapter is chosen"),
            };
            assert_eq!(chosen, AdapterKind::DiscreteGpu, "listed as {order:?}");
        }
    }

    #[test]
    fn among_adapters_of_one_kind_the_first_listed_is_chosen() {
        let candidates = [candidate("first", AdapterKind::Software), warp()];
        assert_eq!(
            select_adapter(&candidates, AdapterPreference::Gpu),
            Selection::Software(0)
        );
    }

    #[test]
    fn wgpus_device_types_map_to_kinds() {
        assert_eq!(
            AdapterKind::from(wgpu::DeviceType::Cpu),
            AdapterKind::Software
        );
        assert_eq!(
            AdapterKind::from(wgpu::DeviceType::DiscreteGpu),
            AdapterKind::DiscreteGpu
        );
        assert_eq!(
            AdapterKind::from(wgpu::DeviceType::IntegratedGpu),
            AdapterKind::IntegratedGpu
        );
        assert_eq!(
            AdapterKind::from(wgpu::DeviceType::VirtualGpu),
            AdapterKind::VirtualGpu
        );
        assert_eq!(
            AdapterKind::from(wgpu::DeviceType::Other),
            AdapterKind::Other
        );
    }
}
