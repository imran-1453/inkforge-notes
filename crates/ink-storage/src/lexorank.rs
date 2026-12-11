//! Base-36 `LexoRank` fractional indexing for $O(1)$ drag-and-drop ordering.
//!
//! Canonical format is `<bucket>|<fixed-6-base36>:<optional-base36-fraction>`
//! (for example `"0|hzzzzz:"`, `"0|hzzzzz:i"`). Keeping the integer prefix fixed-width
//! before `:` ensures byte-wise (`ASCII` / `SQLite` `BINARY`) ordering matches numeric
//! base-36 ordering across every possible length, because `':'` (`0x3A`) sits between
//! `'9'` (`0x39`) and `'a'` (`0x61`) in `ASCII`.

use core::fmt;

use serde::{Deserialize, Serialize};

use crate::error::StorageError;

/// Canonical lowercase base-36 alphabet (`'0'..='9'`, `'a'..='z'`).
pub const LEXO_ALPHABET: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";

/// Default midpoint rank assigned to the first item in an empty scope.
pub const LEXO_INITIAL: &str = "0|hzzzzz:";

/// Length threshold at which the repository layer triggers a scoped rebalance.
pub const LEXO_MAX_LEN: usize = 32;

const RADIX: u64 = 36;
const FIXED_INT_LEN: usize = 6;
/// `36^6 = 2_176_782_336` total slots in the 6-character base-36 integer space.
const FIXED_SPACE: u64 = 2_176_782_336;
const MAX_FIXED_INT: u64 = FIXED_SPACE - 1;
const HEAD_TAIL_STEP: u64 = 8;
const MID_DIGIT: u8 = 18; // 'i'

/// Base-36 fractional-index rank guaranteeing strict lexicographical (`Ord`) ordering.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct LexoRank(String);

impl fmt::Display for LexoRank {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for LexoRank {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl LexoRank {
    /// Parses and validates a `LexoRank` string (`<bucket>|<base36>:<optional-base36>`).
    pub fn parse(raw: &str) -> Result<Self, StorageError> {
        let (bucket, int_part, frac_part) = split_parts(raw)?;
        if bucket.len() != 1
            || !bucket.bytes().all(is_base36_byte)
            || int_part.is_empty()
            || !int_part.bytes().all(is_base36_byte)
            || !frac_part.bytes().all(is_base36_byte)
        {
            return Err(StorageError::InvalidRankFormat(raw.to_string()));
        }
        Ok(Self(raw.to_string()))
    }

    /// Generates an $O(1)$ rank strictly between `prev` and `next` (`prev < result < next`).
    pub fn between(prev: Option<&str>, next: Option<&str>) -> Result<Self, StorageError> {
        match (prev, next) {
            (None, None) => Ok(Self(LEXO_INITIAL.to_string())),
            (None, Some(b_raw)) => {
                let b = Self::parse(b_raw)?;
                before_rank(&b)
            }
            (Some(a_raw), None) => {
                let a = Self::parse(a_raw)?;
                after_rank(&a)
            }
            (Some(a_raw), Some(b_raw)) => {
                let a = Self::parse(a_raw)?;
                let b = Self::parse(b_raw)?;
                between_two(&a, &b)
            }
        }
    }

    /// Returns `true` when this rank has reached [`LEXO_MAX_LEN`] and the scope should rebalance.
    #[must_use]
    pub fn needs_rebalance(&self) -> bool {
        self.0.len() >= LEXO_MAX_LEN
    }

    /// Generates `count` evenly spaced 6-character base-36 ranks (`"0|<6-digits>:"`) in strict order.
    #[must_use]
    pub fn generate_balanced(count: usize) -> Vec<Self> {
        if count == 0 {
            return Vec::new();
        }
        if count == 1 {
            return vec![Self(LEXO_INITIAL.to_string())];
        }

        let count_u64 = u64::try_from(count).unwrap_or(MAX_FIXED_INT);
        let step = FIXED_SPACE / count_u64.saturating_add(1);
        let mut out = Vec::with_capacity(count);

        if step >= 1 {
            for idx in 1..=count_u64 {
                let value = idx.saturating_mul(step).min(MAX_FIXED_INT);
                out.push(Self(format_fixed_rank('0', value)));
            }
            return out;
        }

        // Degenerate fallback if `count >= 36^6 - 1` (impossible in practice on mobile RAM).
        for idx in 0..count {
            let value = u64::try_from(idx).unwrap_or(MAX_FIXED_INT) % FIXED_SPACE;
            out.push(Self(format_fixed_rank('0', value)));
        }
        out
    }

    /// Borrows the underlying rank string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Consumes the wrapper and returns the owned rank `String`.
    #[must_use]
    pub fn into_string(self) -> String {
        self.0
    }
}

fn split_parts(raw: &str) -> Result<(&str, &str, &str), StorageError> {
    let Some((bucket, rest)) = raw.split_once('|') else {
        return Err(StorageError::InvalidRankFormat(raw.to_string()));
    };
    let Some((int_part, frac_part)) = rest.split_once(':') else {
        return Err(StorageError::InvalidRankFormat(raw.to_string()));
    };
    Ok((bucket, int_part, frac_part))
}

#[inline]
const fn is_base36_byte(byte: u8) -> bool {
    matches!(byte, b'0'..=b'9' | b'a'..=b'z')
}

#[inline]
const fn byte_to_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'z' => Some(byte - b'a' + 10),
        _ => None,
    }
}

#[inline]
fn digit_to_char(digit: u8) -> char {
    let byte = LEXO_ALPHABET
        .get(usize::from(digit))
        .copied()
        .unwrap_or(b'0');
    char::from(byte)
}

fn decode_base36_digits(s: &str) -> Result<Vec<u8>, StorageError> {
    let mut digits = Vec::with_capacity(s.len());
    for byte in s.bytes() {
        let Some(digit) = byte_to_digit(byte) else {
            return Err(StorageError::InvalidRankFormat(s.to_string()));
        };
        digits.push(digit);
    }
    Ok(digits)
}

fn decode_fixed_u64(int_part: &str) -> Result<u64, StorageError> {
    let mut acc: u64 = 0;
    for byte in int_part.bytes() {
        let Some(digit) = byte_to_digit(byte) else {
            return Err(StorageError::InvalidRankFormat(int_part.to_string()));
        };
        acc = acc
            .checked_mul(RADIX)
            .and_then(|v| v.checked_add(u64::from(digit)))
            .ok_or_else(|| StorageError::InvalidRankFormat(int_part.to_string()))?;
    }
    Ok(acc)
}

fn format_fixed_rank(bucket: char, mut value: u64) -> String {
    let mut buf = [b'0'; FIXED_INT_LEN];
    for slot in buf.iter_mut().rev() {
        let rem = (value % RADIX) as usize;
        *slot = LEXO_ALPHABET.get(rem).copied().unwrap_or(b'0');
        value /= RADIX;
    }

    let mut out = String::with_capacity(FIXED_INT_LEN + 3);
    out.push(bucket);
    out.push('|');
    for byte in buf {
        out.push(char::from(byte));
    }
    out.push(':');
    out
}

fn format_from_digits(bucket: &str, int_len: usize, digits: &[u8]) -> String {
    let mut out = String::with_capacity(bucket.len() + 2 + digits.len());
    out.push_str(bucket);
    out.push('|');
    for (idx, &digit) in digits.iter().enumerate() {
        if idx == int_len {
            out.push(':');
        }
        out.push(digit_to_char(digit));
    }
    if digits.len() <= int_len {
        out.push(':');
    }
    out
}

fn before_rank(b: &LexoRank) -> Result<LexoRank, StorageError> {
    let (bucket, int_part, frac_part) = split_parts(b.as_str())?;
    let bucket_char = bucket.chars().next().unwrap_or('0');

    if int_part.len() == FIXED_INT_LEN {
        let val = decode_fixed_u64(int_part)?;
        if val > HEAD_TAIL_STEP {
            return Ok(LexoRank(format_fixed_rank(
                bucket_char,
                val - HEAD_TAIL_STEP,
            )));
        }
        if val > 1 {
            return Ok(LexoRank(format_fixed_rank(bucket_char, val - 1)));
        }
        if val == 1 {
            if !frac_part.is_empty() {
                return Ok(LexoRank(format_fixed_rank(bucket_char, 1)));
            }
            return Ok(LexoRank(format!("{bucket}|000000:i")));
        }

        // val == 0 ("0|000000:<frac>")
        if !frac_part.is_empty() {
            let floor = LexoRank(format!("{bucket}|000000:"));
            if let Ok(mid) = between_two(&floor, b) {
                return Ok(mid);
            }
        }
        return Ok(LexoRank(format!("{bucket}|0{int_part}:")));
    }

    // Non-6-char integer prefix (e.g., already extended below "0|000000:" or custom input).
    let all_zeros = int_part.bytes().all(|byte| byte == b'0');
    if all_zeros {
        if !frac_part.is_empty() {
            let floor = LexoRank(format!("{bucket}|{int_part}:"));
            if let Ok(mid) = between_two(&floor, b) {
                return Ok(mid);
            }
        }
        return Ok(LexoRank(format!("{bucket}|0{int_part}:")));
    }

    if !frac_part.is_empty() {
        return Ok(LexoRank(format!("{bucket}|{int_part}:")));
    }

    let mut digits = decode_base36_digits(int_part)?;
    decrement_digits_in_place(&mut digits);
    let now_all_zeros = digits.iter().all(|&d| d == 0);
    if now_all_zeros {
        digits.push(MID_DIGIT);
    }
    Ok(LexoRank(format_from_digits(
        bucket,
        int_part.len(),
        &digits,
    )))
}

fn after_rank(a: &LexoRank) -> Result<LexoRank, StorageError> {
    let (bucket, int_part, frac_part) = split_parts(a.as_str())?;
    let bucket_char = bucket.chars().next().unwrap_or('0');

    if int_part.len() == FIXED_INT_LEN {
        let val = decode_fixed_u64(int_part)?;
        if val <= MAX_FIXED_INT - HEAD_TAIL_STEP {
            return Ok(LexoRank(format_fixed_rank(
                bucket_char,
                val + HEAD_TAIL_STEP,
            )));
        }
        if val < MAX_FIXED_INT {
            return Ok(LexoRank(format_fixed_rank(bucket_char, MAX_FIXED_INT)));
        }

        // At "0|zzzzzz:<frac>": grow or increment the fractional suffix cleanly.
        return Ok(LexoRank(increment_fraction(bucket, int_part, frac_part)?));
    }

    let mut digits = decode_base36_digits(int_part)?;
    if increment_digits_in_place(&mut digits) {
        return Ok(LexoRank(format_from_digits(
            bucket,
            int_part.len(),
            &digits,
        )));
    }
    Ok(LexoRank(increment_fraction(bucket, int_part, frac_part)?))
}

fn increment_fraction(
    bucket: &str,
    int_part: &str,
    frac_part: &str,
) -> Result<String, StorageError> {
    if frac_part.is_empty() {
        return Ok(format!("{bucket}|{int_part}:1"));
    }

    let mut frac_digits = decode_base36_digits(frac_part)?;
    if let Some(last) = frac_digits.last_mut() {
        if *last < 35 {
            *last += 1;
        } else {
            frac_digits.push(1);
        }
    }

    let mut out = String::with_capacity(bucket.len() + int_part.len() + frac_digits.len() + 2);
    out.push_str(bucket);
    out.push('|');
    out.push_str(int_part);
    out.push(':');
    for digit in frac_digits {
        out.push(digit_to_char(digit));
    }
    Ok(out)
}

fn decrement_digits_in_place(digits: &mut [u8]) {
    for slot in digits.iter_mut().rev() {
        if *slot > 0 {
            *slot -= 1;
            return;
        }
        *slot = 35;
    }
}

/// Increments a fixed-length base-36 digit slice by 1; returns `false` on overflow (all `'z'`).
fn increment_digits_in_place(digits: &mut [u8]) -> bool {
    if digits.iter().all(|&d| d == 35) {
        return false;
    }
    for slot in digits.iter_mut().rev() {
        if *slot < 35 {
            *slot += 1;
            return true;
        }
        *slot = 0;
    }
    false
}

fn between_two(a: &LexoRank, b: &LexoRank) -> Result<LexoRank, StorageError> {
    if a.0 >= b.0 {
        return Err(StorageError::InvalidRankOrder {
            prev: a.0.clone(),
            next: b.0.clone(),
        });
    }

    let (a_bucket, a_int, a_frac) = split_parts(a.as_str())?;
    let (b_bucket, b_int, b_frac) = split_parts(b.as_str())?;

    if a_bucket != b_bucket {
        // Any rank strictly after `a` within `a_bucket` remains strictly less than `b`.
        let candidate = after_rank(a)?;
        if a.0 < candidate.0 && candidate.0 < b.0 {
            return Ok(candidate);
        }
        return Err(StorageError::InvalidRankOrder {
            prev: a.0.clone(),
            next: b.0.clone(),
        });
    }

    if a_int.len() != b_int.len() {
        // Because `a_int` and `b_int` have different lengths, `a.0` and `b.0` already
        // diverge at or before the first `:`, so extending `a.0` with `'i'` is strictly
        // between `a.0` and `b.0`.
        let candidate = format!("{}i", a.0);
        if a.0 < candidate && candidate < b.0 {
            return Ok(LexoRank(candidate));
        }
        return Err(StorageError::InvalidRankOrder {
            prev: a.0.clone(),
            next: b.0.clone(),
        });
    }

    let int_len = a_int.len();
    let max_frac = a_frac.len().max(b_frac.len());
    let total_len = int_len + max_frac;

    let mut a_digits = Vec::with_capacity(total_len);
    a_digits.extend(decode_base36_digits(a_int)?);
    a_digits.extend(decode_base36_digits(a_frac)?);
    a_digits.resize(total_len, 0);

    let mut b_digits = Vec::with_capacity(total_len);
    b_digits.extend(decode_base36_digits(b_int)?);
    b_digits.extend(decode_base36_digits(b_frac)?);
    b_digits.resize(total_len, 0);

    if a_digits >= b_digits {
        // Happens only when an external caller passes e.g. `"0|000001:1"` and `"0|000001:10"`,
        // between which no base-36 string exists.
        return Err(StorageError::InvalidRankOrder {
            prev: a.0.clone(),
            next: b.0.clone(),
        });
    }

    let mut mid = midpoint_digits(&a_digits, &b_digits);

    if mid == a_digits {
        // Adjacent values (difference == 1): append the base-36 midpoint digit `'i'`.
        mid.push(MID_DIGIT);
    } else {
        // Strip trailing fractional zeros whenever doing so preserves `a < candidate < b`,
        // preventing un-splittable trailing-zero ranks.
        while mid.len() > int_len && mid.last() == Some(&0) {
            let trimmed_len = mid.len() - 1;
            let Some(prefix) = mid.get(..trimmed_len) else {
                break;
            };
            let trimmed_str = format_from_digits(a_bucket, int_len, prefix);
            if a.0 < trimmed_str && trimmed_str < b.0 {
                mid.pop();
            } else {
                break;
            }
        }
    }

    let candidate = format_from_digits(a_bucket, int_len, &mid);
    if a.0 < candidate && candidate < b.0 {
        Ok(LexoRank(candidate))
    } else {
        Err(StorageError::InvalidRankOrder {
            prev: a.0.clone(),
            next: b.0.clone(),
        })
    }
}

/// Arbitrary-precision base-36 floor midpoint `floor((a + b) / 2)` for equal-length digit slices.
fn midpoint_digits(a_digits: &[u8], b_digits: &[u8]) -> Vec<u8> {
    let total_len = a_digits.len();
    let mut sum = vec![0u8; total_len];
    let mut carry: u16 = 0;
    for idx in (0..total_len).rev() {
        let da = u16::from(a_digits.get(idx).copied().unwrap_or(0));
        let db = u16::from(b_digits.get(idx).copied().unwrap_or(0));
        let total = da + db + carry;
        if let Some(slot) = sum.get_mut(idx) {
            *slot = (total % 36) as u8;
        }
        carry = total / 36;
    }

    let mut mid = vec![0u8; total_len];
    let mut rem: u16 = carry;
    for idx in 0..total_len {
        let digit = u16::from(sum.get(idx).copied().unwrap_or(0));
        let current = rem * 36 + digit;
        if let Some(slot) = mid.get_mut(idx) {
            *slot = (current / 2) as u8;
        }
        rem = current % 2;
    }
    mid
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn assert_strictly_sorted(ranks: &[LexoRank]) {
        for pair in ranks.windows(2) {
            assert!(
                pair[0] < pair[1],
                "ordering violated: {:?} is not < {:?}",
                pair[0],
                pair[1]
            );
        }
    }

    #[test]
    fn parse_validates_format_strictly() {
        assert!(LexoRank::parse(LEXO_INITIAL).is_ok());
        assert!(LexoRank::parse("0|000000:i").is_ok());
        assert!(LexoRank::parse("1|a0z9:12ab").is_ok());

        for bad in [
            "",
            "0|hzzzzz",
            "hzzzzz:",
            "|hzzzzz:",
            "0|:",
            "00|hzzzzz:",
            "0|HZZZZZ:",
            "0|hzzzzz:I",
            "0|hzz:zz:",
            "0|hzz|zz:",
        ] {
            assert!(
                matches!(
                    LexoRank::parse(bad),
                    Err(StorageError::InvalidRankFormat(_))
                ),
                "expected InvalidRankFormat for '{bad}'"
            );
        }
    }

    #[test]
    fn between_rejects_equal_or_inverted_bounds() {
        assert!(matches!(
            LexoRank::between(Some("0|hzzzzz:"), Some("0|hzzzzz:")),
            Err(StorageError::InvalidRankOrder { .. })
        ));
        assert!(matches!(
            LexoRank::between(Some("0|i00000:"), Some("0|hzzzzz:")),
            Err(StorageError::InvalidRankOrder { .. })
        ));
    }

    #[test]
    fn between_handles_extreme_min_and_max_boundaries() {
        // Head inserts starting from the absolute 6-digit floor.
        let mut cursor = LexoRank::parse("0|000000:").expect("floor should parse");
        for _ in 0..100 {
            let prev = LexoRank::between(None, Some(cursor.as_str()))
                .expect("head insert below floor must succeed");
            assert!(prev < cursor, "{prev} must be < {cursor}");
            let mid = LexoRank::between(Some(prev.as_str()), Some(cursor.as_str()))
                .expect("between extended floor ranks must succeed");
            assert!(prev < mid && mid < cursor);
            cursor = prev;
        }

        // Tail inserts starting from the absolute 6-digit ceiling.
        let mut tail = LexoRank::parse("0|zzzzzz:").expect("ceiling should parse");
        for _ in 0..200 {
            let next = LexoRank::between(Some(tail.as_str()), None)
                .expect("tail insert above ceiling must succeed");
            assert!(tail < next, "{tail} must be < {next}");
            let mid = LexoRank::between(Some(tail.as_str()), Some(next.as_str()))
                .expect("between extended ceiling ranks must succeed");
            assert!(tail < mid && mid < next);
            tail = next;
        }
    }

    #[test]
    fn arbitrary_precision_midpoint_never_overflows_past_u128() {
        // 50 fractional characters exceeds u128 base-36 capacity (~24 chars).
        let a = format!("0|000001:{}", "a".repeat(50));
        let b = format!("0|000001:{}b", "a".repeat(49));
        let mid = LexoRank::between(Some(&a), Some(&b))
            .expect("arbitrary-precision midpoint must not overflow");
        assert!(a.as_str() < mid.as_str() && mid.as_str() < b.as_str());
        assert!(mid.needs_rebalance());
    }

    #[test]
    fn stress_10k_head_tail_middle_with_periodic_rebalance() {
        let mut ranks = vec![LexoRank::between(None, None).expect("initial rank")];
        let mut rebalance_count = 0usize;

        // 3,000 head inserts
        for _ in 0..3_000 {
            let next = ranks[0].as_str();
            let inserted = LexoRank::between(None, Some(next)).expect("head insert");
            assert!(inserted < ranks[0]);
            let needs = inserted.needs_rebalance();
            ranks.insert(0, inserted);
            if needs {
                ranks = LexoRank::generate_balanced(ranks.len());
                rebalance_count += 1;
            }
        }
        assert_strictly_sorted(&ranks);

        // 3,000 tail inserts
        for _ in 0..3_000 {
            let prev = ranks.last().expect("non-empty").as_str();
            let inserted = LexoRank::between(Some(prev), None).expect("tail insert");
            assert!(ranks.last().expect("non-empty") < &inserted);
            let needs = inserted.needs_rebalance();
            ranks.push(inserted);
            if needs {
                ranks = LexoRank::generate_balanced(ranks.len());
                rebalance_count += 1;
            }
        }
        assert_strictly_sorted(&ranks);

        // 4,000 repeated middle inserts at the exact same hot spot (worst-case density)
        for _ in 0..4_000 {
            let mid_idx = ranks.len() / 2;
            let prev = ranks[mid_idx - 1].as_str();
            let next = ranks[mid_idx].as_str();
            let inserted = LexoRank::between(Some(prev), Some(next)).expect("middle insert");
            assert!(ranks[mid_idx - 1] < inserted && inserted < ranks[mid_idx]);
            let needs = inserted.needs_rebalance();
            ranks.insert(mid_idx, inserted);
            if needs {
                ranks = LexoRank::generate_balanced(ranks.len());
                rebalance_count += 1;
            }
        }

        assert_eq!(ranks.len(), 10_001);
        assert!(
            rebalance_count > 0,
            "4,000 hot-spot middle inserts should trigger scoped rebalance"
        );
        assert_strictly_sorted(&ranks);
    }

    #[test]
    fn generate_balanced_produces_strictly_sorted_keys_for_large_counts() {
        assert_eq!(LexoRank::generate_balanced(0), Vec::<LexoRank>::new());
        assert_eq!(LexoRank::generate_balanced(1)[0].as_str(), LEXO_INITIAL);

        for count in [2, 10, 1_000, 100_000] {
            let ranks = LexoRank::generate_balanced(count);
            assert_eq!(ranks.len(), count);
            assert_strictly_sorted(&ranks);
            for rank in &ranks {
                assert_eq!(rank.as_str().len(), 9);
                assert!(!rank.needs_rebalance());
            }
        }
    }

    proptest! {
        #[test]
        fn proptest_between_preserves_strict_order(
            a_val in 1u64..1_000_000_000u64,
            delta in 1u64..1_000_000_000u64,
        ) {
            let b_val = (a_val + delta).min(MAX_FIXED_INT);
            prop_assume!(a_val < b_val);
            let a = format_fixed_rank('0', a_val);
            let b = format_fixed_rank('0', b_val);
            let mid = LexoRank::between(Some(&a), Some(&b)).expect("midpoint must succeed");
            prop_assert!(a.as_str() < mid.as_str());
            prop_assert!(mid.as_str() < b.as_str());
        }
    }
}
