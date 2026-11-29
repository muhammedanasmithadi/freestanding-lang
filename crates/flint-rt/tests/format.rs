//! Formatter checks. Each one asserts an exact byte sequence, never a value a
//! helper computed.

fn collected_u64(value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    flint_rt::io::write_u64(&mut |byte| out.push(byte), value);
    out
}

fn collected_hex_u64(value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    flint_rt::io::write_hex_u64(&mut |byte| out.push(byte), value);
    out
}

fn collected_str(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    flint_rt::io::write_str(&mut |byte| out.push(byte), text);
    out
}

#[test]
fn write_u64_prints_zero_as_a_single_zero() {
    assert_eq!(collected_u64(0), &b"0"[..]);
}

#[test]
fn write_u64_prints_a_value_one_past_32_bits() {
    assert_eq!(collected_u64(4294967296), &b"4294967296"[..]);
}

#[test]
fn write_u64_prints_the_largest_value_it_can_hold() {
    assert_eq!(collected_u64(u64::MAX), &b"18446744073709551615"[..]);
}

#[test]
fn write_u64_carries_no_leading_zero() {
    assert_eq!(collected_u64(7), &b"7"[..]);
    assert_eq!(collected_u64(100), &b"100"[..]);
    assert_eq!(collected_u64(1000), &b"1000"[..]);
}

#[test]
fn write_hex_u64_prints_zero_as_a_single_zero() {
    assert_eq!(collected_hex_u64(0), &b"0"[..]);
}

#[test]
fn write_hex_u64_prints_lower_case_and_no_prefix() {
    assert_eq!(collected_hex_u64(0x7f3a), &b"7f3a"[..]);
}

#[test]
fn write_hex_u64_prints_the_largest_value_it_can_hold() {
    assert_eq!(collected_hex_u64(u64::MAX), &b"ffffffffffffffff"[..]);
}

#[test]
fn write_str_hands_out_the_exact_bytes() {
    assert_eq!(collected_str(""), &b""[..]);
    assert_eq!(collected_str("flint\n"), &b"flint\n"[..]);
    assert_eq!(collected_str("0x1F = 31"), &b"0x1F = 31"[..]);
    assert_eq!(collected_str("space  end"), &b"space  end"[..]);
}

#[test]
fn write_str_keeps_multi_byte_code_points_intact() {
    assert_eq!(
        collected_str("héllo"),
        &[0x68, 0xc3, 0xa9, 0x6c, 0x6c, 0x6f]
    );
}
