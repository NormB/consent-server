// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Cuts a pcap file to a time.

use std::io::{self, Read, Write};

const HEAD: usize = 24;
const PACKET_HEAD: usize = 16;
/// The longest packet that is copied, in bytes.
const MAX_PACKET: usize = 1 << 20;

/// Copies the packets of `from` whose time, in milliseconds since 1970, is in one of
/// `keep`: from the first time until just before the second. Returns how many there
/// were. A last packet that is not whole is left out: the recording was cut there.
pub(super) fn cut(from: &mut impl Read, to: &mut impl Write, keep: (u64, u64)) -> io::Result<u64> {
    let wrong = |text: &str| io::Error::new(io::ErrorKind::InvalidData, text.to_owned());
    let mut head = [0; HEAD];
    from.read_exact(&mut head)?;
    // The number says the order of the bytes, and whether a fraction of a second is
    // counted in microseconds or nanoseconds.
    let (is_little, per_ms) = match head[..4] {
        [0xd4, 0xc3, 0xb2, 0xa1] => (true, 1_000),
        [0xa1, 0xb2, 0xc3, 0xd4] => (false, 1_000),
        [0x4d, 0x3c, 0xb2, 0xa1] => (true, 1_000_000),
        [0xa1, 0xb2, 0x3c, 0x4d] => (false, 1_000_000),
        _ => return Err(wrong("this is no pcap file")),
    };
    to.write_all(&head)?;
    let mut kept = 0;
    let mut packet_head = [0; PACKET_HEAD];
    let mut packet = Vec::new();
    loop {
        match from.read_exact(&mut packet_head) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(kept),
            Err(error) => return Err(error),
        }
        let number = |place: usize| {
            let mut bytes = [0; 4];
            bytes.copy_from_slice(&packet_head[4 * place..4 * place + 4]);
            if is_little { u32::from_le_bytes(bytes) } else { u32::from_be_bytes(bytes) }
        };
        let time = u64::from(number(0)) * 1000 + u64::from(number(1)) / per_ms;
        let len = usize::try_from(number(2)).unwrap_or(usize::MAX);
        if len > MAX_PACKET {
            return Err(wrong("a packet is too long"));
        }
        packet.resize(len, 0);
        match from.read_exact(&mut packet) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(kept),
            Err(error) => return Err(error),
        }
        if (keep.0..keep.1).contains(&time) {
            to.write_all(&packet_head)?;
            to.write_all(&packet)?;
            kept += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file with a packet for each time in microseconds. Its content is its number.
    fn file(times: &[u64], little: bool) -> Vec<u8> {
        let word = |number: u32| if little { number.to_le_bytes() } else { number.to_be_bytes() };
        let mut file = word(0xa1b2_c3d4).to_vec();
        file.extend([0; 20]);
        for (number, time) in (0u32..).zip(times) {
            let second = u32::try_from(time / 1_000_000).expect("a second");
            let rest = u32::try_from(time % 1_000_000).expect("a fraction");
            for part in [second, rest, 4, 4, number] {
                file.extend(word(part));
            }
        }
        file
    }

    #[test]
    fn only_packets_of_the_time_are_kept() {
        let times = [9_999_999, 10_000_000, 10_500_000, 11_999_999, 12_000_000];
        for little in [true, false] {
            let whole = file(&times, little);
            let mut out = Vec::new();
            let kept = cut(&mut &whole[..], &mut out, (10_000, 12_000)).expect("a file");
            assert_eq!(kept, 3);
            assert_eq!(out[24..], whole[44..104]);
            // One that is cut in its last packet.
            let kept = cut(&mut &whole[..whole.len() - 21], &mut Vec::new(), (0, 99_000));
            assert_eq!(kept.expect("a file"), 3);
        }
        assert!(cut(&mut &[7; 100][..], &mut Vec::new(), (0, 1)).is_err());
    }
}
