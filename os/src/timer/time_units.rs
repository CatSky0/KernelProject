//! Convert user durations to the single hardware timebase.
pub(super) fn ceil_units(value: usize, hz: usize, units_per_second: usize) -> Option<usize> {
    let ticks = (value as u128 * hz as u128).div_ceil(units_per_second as u128);
    (ticks <= isize::MAX as u128).then_some(ticks as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_up_and_rejects_out_of_range() {
        assert_eq!(ceil_units(0, 10_000_000, 1_000), Some(0));
        assert_eq!(ceil_units(1, 10_000_000, 1_000), Some(10_000));
        assert_eq!(ceil_units(1, 32_768, 1_000_000), Some(1));
        assert_eq!(ceil_units(usize::MAX, 10_000_000, 1_000), None);
        assert_eq!(ceil_units(usize::MAX, 10_000_000, 1_000_000), None);
    }
}
