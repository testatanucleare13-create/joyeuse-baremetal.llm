//! Hardware-independent ARM Generic Timer counter and time arithmetic.
//!
//! This module performs no system-register or MMIO access and does not
//! represent timer programming or interrupt delivery. `CounterSource` is an
//! abstraction only; implementing it does not attest hardware availability.

/// Counter reading in ticks.
///
/// Wraparound arithmetic in this module assumes a full 64-bit counter operating
/// modulo 2^64. This type's `u64` width does not establish the width of any
/// physical hardware counter: Joyeuse's implemented system counter width is
/// `UNKNOWN`, and narrower counters (for example, a hypothetical 56-bit
/// implementation) would wrap before `2^64`. A future AArch64 backend must
/// verify the implemented hardware width against authoritative CPU/architecture
/// documentation and adapt or extend counter values if narrower than 64 bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CounterTicks(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nanoseconds(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CounterFrequency(u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeError {
    ZeroFrequency,
    Overflow,
    IntervalTooLong,
}

/// Rounding mode for integer tick/nanosecond conversions.
///
/// Only directed rounding is provided (no nearest-rounding mode).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rounding {
    /// Round toward zero (mathematical floor for non-negative values).
    Down,
    /// Round away from zero (mathematical ceil for non-negative values).
    Up,
}

impl CounterFrequency {
    pub const fn from_hz(hz: u32) -> Result<Self, TimeError> {
        if hz == 0 { Err(TimeError::ZeroFrequency) } else { Ok(Self(hz)) }
    }

    pub const fn hz(self) -> u32 { self.0 }

    /// Convert ticks to nanoseconds, rounding according to `rounding`.
    ///
    /// Computes the exact rational `ticks * 1_000_000_000 / self.hz()` using
    /// `u128` intermediates (which cannot overflow for any `u64` ticks and
    /// `u32` frequency), then applies `Rounding::Down` (floor) or
    /// `Rounding::Up` (ceil).
    ///
    /// With `Rounding::Down`, strictly positive inputs smaller than 1 ns are
    /// truncated to `Nanoseconds(0)`. Callers requiring a non-zero minimum
    /// duration should use `Rounding::Up`.
    ///
    /// Returns `Err(TimeError::Overflow)` when the rounded result exceeds
    /// `u64::MAX`, including when the quotient equals `u64::MAX`, the remainder
    /// is non-zero, and `rounding` is `Rounding::Up`.
    pub fn ticks_to_ns(self, ticks: CounterTicks, rounding: Rounding) -> Result<Nanoseconds, TimeError> {
        let numerator = (ticks.0 as u128) * 1_000_000_000u128;
        let divisor = self.0 as u128;
        let q = numerator / divisor;
        let rem = numerator % divisor;
        let value = q + u128::from(rounding == Rounding::Up && rem != 0);
        u64::try_from(value).map(Nanoseconds).map_err(|_| TimeError::Overflow)
    }

    /// Convert nanoseconds to ticks, rounding according to `rounding`.
    ///
    /// Computes the exact rational `ns * self.hz() / 1_000_000_000` using
    /// `u128` intermediates (which cannot overflow for any `u64` nanoseconds
    /// and `u32` frequency), then applies `Rounding::Down` (floor) or
    /// `Rounding::Up` (ceil).
    ///
    /// With `Rounding::Down`, strictly positive inputs smaller than 1 tick are
    /// truncated to `CounterTicks(0)`. Callers requiring a non-zero minimum
    /// wait/interval should use `Rounding::Up`.
    ///
    /// Returns `Err(TimeError::Overflow)` when the rounded result exceeds
    /// `u64::MAX`, including when the quotient equals `u64::MAX`, the remainder
    /// is non-zero, and `rounding` is `Rounding::Up`.
    pub fn ns_to_ticks(self, ns: Nanoseconds, rounding: Rounding) -> Result<CounterTicks, TimeError> {
        let numerator = (ns.0 as u128) * self.0 as u128;
        let divisor = 1_000_000_000u128;
        let q = numerator / divisor;
        let rem = numerator % divisor;
        let value = q + u128::from(rounding == Rounding::Up && rem != 0);
        u64::try_from(value).map(CounterTicks).map_err(|_| TimeError::Overflow)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TickInterval(CounterTicks);

impl TickInterval {
    /// Create a validated tick interval strictly shorter than half the 64-bit
    /// wrapping counter range (`ticks < 2^63`).
    ///
    /// A zero interval (`ticks == 0`) is permitted and represents an immediate
    /// interval: `Deadline::after(now, interval).reached(now)` is `true`.
    ///
    /// Returns `Err(TimeError::IntervalTooLong)` if `ticks >= 2^63`.
    /// Keeping intervals below `2^63` is necessary—but not by itself
    /// sufficient—for unambiguous deadline ordering; see `Deadline::reached`.
    pub const fn new(ticks: u64) -> Result<Self, TimeError> {
        if ticks >= (1u64 << 63) { Err(TimeError::IntervalTooLong) }
        else { Ok(Self(CounterTicks(ticks))) }
    }
    pub const fn ticks(self) -> CounterTicks { self.0 }
}

/// A deadline expressed as an absolute tick value in a 64-bit wrapping
/// counter domain (modulo 2^64).
///
/// See `CounterTicks` for counter-width assumptions and requirements on future
/// AArch64 backends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Deadline(CounterTicks);

impl Deadline {
    /// Compute a deadline `interval` ticks after `now`, modulo 2^64.
    pub const fn after(now: CounterTicks, interval: TickInterval) -> Self {
        Self(CounterTicks(now.0.wrapping_add(interval.0.0)))
    }
    pub const fn at(self) -> CounterTicks { self.0 }
    /// Return whether `now` has reached or passed this deadline modulo 2^64.
    ///
    /// Equivalent to `(now.wrapping_sub(self) as i64) >= 0`. The comparison
    /// partitions the `2^64` ring into two disjoint half-intervals of size
    /// `2^63`:
    /// - Reached (`true`): `now.wrapping_sub(self) ∈ [0, 2^63 - 1]`
    ///   (i.e. `self ..= self + 2^63 - 1` mod `2^64`).
    /// - Not reached (`false`): `now.wrapping_sub(self) ∈ [2^63, 2^64 - 1]`
    ///   (i.e. `self - 2^63 ..= self - 1` mod `2^64`, including the ambiguous
    ///   antipode `self + 2^63 ≡ self - 2^63`).
    ///
    /// Keeping `TickInterval < 2^63` alone is **not** sufficient for valid
    /// ordering. For a deadline `d = Deadline::after(start, interval)`, callers
    /// must ensure:
    /// - **Monotone sampling** advancing from `start` (no backwards jump or
    ///   backtracking relative to `start`);
    /// - **Bounded elapsed time:** total ticks elapsed since `start` stays
    ///   strictly less than `interval + 2^63` (equivalently, the deadline has
    ///   not been overdue past `d` by `>= 2^63` ticks);
    /// - **No ambiguous step** of length `>= 2^63` ticks between observations.
    ///
    /// Edge cases inherent to modular half-range comparison:
    /// - At the exact antipode (`now == self + 2^63 (mod 2^64)`), the wrapped
    ///   difference equals `2^63`, so this method returns `false`.
    /// - Stale deadlines polled `>= 2^63` ticks past `self` silently flip back
    ///   to `false`.
    /// - A non-monotonic `now` that moves backwards before `start` can falsely
    ///   return `true` when `interval` is near `2^63 - 1`.
    pub const fn reached(self, now: CounterTicks) -> bool {
        now.0.wrapping_sub(self.0.0) < (1u64 << 63)
    }
}

/// A read-only counter provider. This trait alone makes no claim that its
/// implementation reads a physical device.
pub trait CounterSource {
    fn frequency(&self) -> CounterFrequency;
    fn read(&mut self) -> CounterTicks;
}

/// Deterministic host source for arithmetic and consumer tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MockCounter {
    frequency: CounterFrequency,
    ticks: CounterTicks,
}

impl MockCounter {
    pub const fn new(frequency: CounterFrequency, ticks: CounterTicks) -> Self {
        Self { frequency, ticks }
    }
    pub fn set(&mut self, ticks: CounterTicks) { self.ticks = ticks; }
}

impl CounterSource for MockCounter {
    fn frequency(&self) -> CounterFrequency { self.frequency }
    fn read(&mut self) -> CounterTicks { self.ticks }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_zero_frequency_and_converts_exact_values() {
        assert_eq!(CounterFrequency::from_hz(0), Err(TimeError::ZeroFrequency));
        let f = CounterFrequency::from_hz(10_000_000).unwrap();
        assert_eq!(f.ticks_to_ns(CounterTicks(25), Rounding::Down), Ok(Nanoseconds(2_500)));
        assert_eq!(f.ns_to_ticks(Nanoseconds(2_500), Rounding::Down), Ok(CounterTicks(25)));
    }

    #[test]
    fn conversion_rounding_is_explicit() {
        let f = CounterFrequency::from_hz(3).unwrap();
        assert_eq!(f.ticks_to_ns(CounterTicks(1), Rounding::Down), Ok(Nanoseconds(333_333_333)));
        assert_eq!(f.ticks_to_ns(CounterTicks(1), Rounding::Up), Ok(Nanoseconds(333_333_334)));
        assert_eq!(f.ns_to_ticks(Nanoseconds(1), Rounding::Down), Ok(CounterTicks(0)));
        assert_eq!(f.ns_to_ticks(Nanoseconds(1), Rounding::Up), Ok(CounterTicks(1)));
    }

    #[test]
    fn reports_conversion_overflow() {
        let slow = CounterFrequency::from_hz(1).unwrap();
        let fast = CounterFrequency::from_hz(u32::MAX).unwrap();
        assert_eq!(slow.ticks_to_ns(CounterTicks(u64::MAX), Rounding::Up), Err(TimeError::Overflow));
        assert_eq!(fast.ns_to_ticks(Nanoseconds(u64::MAX), Rounding::Up), Err(TimeError::Overflow));
    }

    #[test]
    fn deadline_handles_wrap_and_interval_limits() {
        assert_eq!(TickInterval::new(1u64 << 63), Err(TimeError::IntervalTooLong));
        let d = Deadline::after(CounterTicks(u64::MAX - 2), TickInterval::new(4).unwrap());
        assert_eq!(d.at(), CounterTicks(1));
        assert!(!d.reached(CounterTicks(0)));
        assert!(d.reached(CounterTicks(1)));
        assert!(d.reached(CounterTicks(2)));
    }

    #[test]
    fn mock_counter_is_deterministic() {
        let f = CounterFrequency::from_hz(24_000_000).unwrap();
        let mut c = MockCounter::new(f, CounterTicks(7));
        assert_eq!(c.frequency(), f);
        assert_eq!(c.read(), CounterTicks(7));
        c.set(CounterTicks(9));
        assert_eq!(c.read(), CounterTicks(9));
    }

    #[test]
    fn zero_inputs_and_1ghz_identity() {
        let f = CounterFrequency::from_hz(3).unwrap();
        assert_eq!(f.ticks_to_ns(CounterTicks(0), Rounding::Down), Ok(Nanoseconds(0)));
        assert_eq!(f.ticks_to_ns(CounterTicks(0), Rounding::Up), Ok(Nanoseconds(0)));
        assert_eq!(f.ns_to_ticks(Nanoseconds(0), Rounding::Down), Ok(CounterTicks(0)));
        assert_eq!(f.ns_to_ticks(Nanoseconds(0), Rounding::Up), Ok(CounterTicks(0)));

        let one_ghz = CounterFrequency::from_hz(1_000_000_000).unwrap();
        assert_eq!(
            one_ghz.ticks_to_ns(CounterTicks(u64::MAX), Rounding::Down),
            Ok(Nanoseconds(u64::MAX))
        );
        assert_eq!(
            one_ghz.ticks_to_ns(CounterTicks(u64::MAX), Rounding::Up),
            Ok(Nanoseconds(u64::MAX))
        );
        assert_eq!(
            one_ghz.ns_to_ticks(Nanoseconds(u64::MAX), Rounding::Down),
            Ok(CounterTicks(u64::MAX))
        );
        assert_eq!(
            one_ghz.ns_to_ticks(Nanoseconds(u64::MAX), Rounding::Up),
            Ok(CounterTicks(u64::MAX))
        );
    }

    #[test]
    fn extreme_frequencies_and_sub_unit_truncation() {
        let slow = CounterFrequency::from_hz(1).unwrap();
        assert_eq!(slow.ns_to_ticks(Nanoseconds(u64::MAX), Rounding::Down), Ok(CounterTicks(18_446_744_073)));
        assert_eq!(slow.ns_to_ticks(Nanoseconds(u64::MAX), Rounding::Up), Ok(CounterTicks(18_446_744_074)));

        let fast = CounterFrequency::from_hz(u32::MAX).unwrap();
        assert_eq!(
            fast.ticks_to_ns(CounterTicks(u64::MAX), Rounding::Down),
            Ok(Nanoseconds(0x3b9a_ca00_3b9a_ca00))
        );
        assert_eq!(
            fast.ticks_to_ns(CounterTicks(u64::MAX), Rounding::Up),
            Ok(Nanoseconds(0x3b9a_ca00_3b9a_ca00))
        );
        assert_eq!(fast.ticks_to_ns(CounterTicks(1), Rounding::Down), Ok(Nanoseconds(0)));
        assert_eq!(fast.ticks_to_ns(CounterTicks(1), Rounding::Up), Ok(Nanoseconds(1)));

        // Typical 19.2 MHz arithmetic check only; does not assert Joyeuse CNTFRQ_EL0.
        let typical = CounterFrequency::from_hz(19_200_000).unwrap();
        assert_eq!(typical.ns_to_ticks(Nanoseconds(50), Rounding::Down), Ok(CounterTicks(0)));
        assert_eq!(typical.ns_to_ticks(Nanoseconds(50), Rounding::Up), Ok(CounterTicks(1)));
    }

    #[test]
    fn conversion_overflow_down_and_rounding_up_boundary() {
        let slow = CounterFrequency::from_hz(1).unwrap();
        let fast = CounterFrequency::from_hz(u32::MAX).unwrap();
        assert_eq!(slow.ticks_to_ns(CounterTicks(u64::MAX), Rounding::Down), Err(TimeError::Overflow));
        assert_eq!(fast.ns_to_ticks(Nanoseconds(u64::MAX), Rounding::Down), Err(TimeError::Overflow));

        // q == u64::MAX with non-zero remainder: Down succeeds, Up overflows.
        let below_ghz = CounterFrequency::from_hz(999_999_999).unwrap();
        assert_eq!(
            below_ghz.ticks_to_ns(CounterTicks(18_446_744_055_262_807_542), Rounding::Down),
            Ok(Nanoseconds(u64::MAX))
        );
        assert_eq!(
            below_ghz.ticks_to_ns(CounterTicks(18_446_744_055_262_807_542), Rounding::Up),
            Err(TimeError::Overflow)
        );

        let above_ghz = CounterFrequency::from_hz(1_000_000_001).unwrap();
        assert_eq!(
            above_ghz.ns_to_ticks(Nanoseconds(18_446_744_055_262_807_560), Rounding::Down),
            Ok(CounterTicks(u64::MAX))
        );
        assert_eq!(
            above_ghz.ns_to_ticks(Nanoseconds(18_446_744_055_262_807_560), Rounding::Up),
            Err(TimeError::Overflow)
        );
    }

    #[test]
    fn deadline_boundaries_antipode_and_non_monotonic_characterization() {
        let zero = TickInterval::new(0).unwrap();
        assert!(Deadline::after(CounterTicks(42), zero).reached(CounterTicks(42)));

        let max = TickInterval::new((1u64 << 63) - 1).unwrap();
        assert_eq!(max.ticks(), CounterTicks((1u64 << 63) - 1));
        assert_eq!(TickInterval::new(u64::MAX), Err(TimeError::IntervalTooLong));

        let d_wrap_one = Deadline::after(CounterTicks(u64::MAX), TickInterval::new(1).unwrap());
        assert_eq!(d_wrap_one.at(), CounterTicks(0));
        assert!(!d_wrap_one.reached(CounterTicks(u64::MAX)));
        assert!(d_wrap_one.reached(CounterTicks(0)));

        let d = Deadline::after(CounterTicks(u64::MAX - 2), TickInterval::new(4).unwrap());
        assert_eq!(d.at(), CounterTicks(1));
        assert!(!d.reached(CounterTicks(u64::MAX - 2)));
        assert!(!d.reached(CounterTicks(u64::MAX - 1)));
        assert!(!d.reached(CounterTicks(u64::MAX)));
        assert!(!d.reached(CounterTicks(0)));
        assert!(d.reached(CounterTicks(1)));

        // Exact antipode characterization: flips from true to false at +2^63.
        let antipode_base = Deadline::after(CounterTicks(0), TickInterval::new(1).unwrap());
        assert!(antipode_base.reached(CounterTicks(1u64.wrapping_add((1u64 << 63) - 1))));
        assert!(!antipode_base.reached(CounterTicks(1u64.wrapping_add(1u64 << 63))));

        // Non-monotonic observation characterization: moving backwards before start
        // with a near-half-range interval falsely reports reached.
        let start = CounterTicks(100);
        let far = Deadline::after(start, max);
        assert!(far.reached(CounterTicks(98)));
    }
}
