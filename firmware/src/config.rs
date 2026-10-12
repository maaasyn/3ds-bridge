//! Compile-time remapping. Edit here, then `mise run flash`.
use bridge_core::remap::Profile;

// LABELS preserves current behavior. POSITIONS swaps A/B and X/Y.
// For custom mappings, use a const block, modify Profile::LABELS, then return it.
pub const MAPPING: Profile = Profile::LABELS;
