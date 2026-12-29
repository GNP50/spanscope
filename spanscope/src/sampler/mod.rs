//! Call stacks behind `analysis.sections["sampling"]`, taken by a timer signal.

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod collect;

/// Platforms without the sampler record nothing.
#[cfg(not(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
mod collect {
    use spanscope_core::sampler::Sampling;

    pub(crate) fn pause(_paused: bool) -> bool {
        false
    }

    pub(crate) fn set_chain(_chain: Option<u32>) {}

    #[cfg(test)]
    pub(crate) fn sampled_chain() -> Option<Option<u32>> {
        Some(None)
    }

    pub(crate) fn start(_rate: u32) -> bool {
        false
    }

    pub(crate) fn snapshot() -> Option<Sampling> {
        None
    }
}

#[cfg(test)]
pub(crate) use collect::sampled_chain;
pub(crate) use collect::{pause, set_chain, snapshot, start};
