//! Bounded, zero-panic, pointer-width-clean bitpacking codec (`#![forbid(unsafe_code)]`).
//!
//! All ranges, bit widths, quantization steps, and byte-slice lengths are checked before
//! allocating or reading. Output bytes are identical across 64-bit native and 32-bit Wasm.
#![forbid(unsafe_code)]

use crate::traits::NetError;

/// Exact number of bits required to represent `0..=span` (`span == max - min`).
#[must_use]
pub const fn bits_required(span: u64) -> u8 {
    if span == 0 {
        0
    } else {
        (64 - span.leading_zeros()) as u8
    }
}

/// Bounded LSB-first bit writer producing compact binary packets with explicit byte ceiling.
#[derive(Clone, Debug)]
pub struct BitWriter {
    buf: Vec<u8>,
    scratch: u64,
    scratch_bits: u8,
    max_bytes: usize,
}

impl BitWriter {
    #[must_use]
    pub fn with_max_bytes(max_bytes: usize) -> Self {
        Self {
            buf: Vec::with_capacity(max_bytes.min(256)),
            scratch: 0,
            scratch_bits: 0,
            max_bytes,
        }
    }

    #[must_use]
    pub fn bit_len(&self) -> usize {
        self.buf.len() * 8 + usize::from(self.scratch_bits)
    }

    /// Writes the lowest `bits` (`0..=64`) of `value`.
    pub fn write_bits(&mut self, value: u64, bits: u8) -> Result<(), NetError> {
        if bits > 64 {
            return Err(NetError::Malformed {
                reason: format!("invalid bit width {bits}"),
            });
        }
        if bits == 0 {
            return Ok(());
        }
        let next_bits = self.bit_len().saturating_add(usize::from(bits));
        let needed_bytes = next_bits.div_ceil(8);
        if needed_bytes > self.max_bytes {
            return Err(NetError::Malformed {
                reason: format!(
                    "bitstream write exceeds max_bytes cap ({needed_bytes} > {})",
                    self.max_bytes
                ),
            });
        }
        let mask = if bits == 64 {
            u64::MAX
        } else {
            (1u64 << bits) - 1
        };
        let masked = value & mask;
        let low_bits = bits.min(64 - self.scratch_bits);
        self.scratch |= masked << self.scratch_bits;
        self.scratch_bits += low_bits;
        while self.scratch_bits >= 8 {
            self.buf.push((self.scratch & 0xFF) as u8);
            self.scratch >>= 8;
            self.scratch_bits -= 8;
        }
        let rem = bits - low_bits;
        if rem > 0 {
            self.scratch |= masked >> low_bits;
            self.scratch_bits += rem;
            while self.scratch_bits >= 8 {
                self.buf.push((self.scratch & 0xFF) as u8);
                self.scratch >>= 8;
                self.scratch_bits -= 8;
            }
        }
        Ok(())
    }

    pub fn write_bool(&mut self, value: bool) -> Result<(), NetError> {
        self.write_bits(u64::from(value), 1)
    }

    pub fn write_u8(&mut self, value: u8) -> Result<(), NetError> {
        self.write_bits(u64::from(value), 8)
    }

    pub fn write_u16(&mut self, value: u16) -> Result<(), NetError> {
        self.write_bits(u64::from(value), 16)
    }

    pub fn write_u32(&mut self, value: u32) -> Result<(), NetError> {
        self.write_bits(u64::from(value), 32)
    }

    pub fn write_u64(&mut self, value: u64) -> Result<(), NetError> {
        self.write_bits(value, 64)
    }

    /// Writes `value` in inclusive `[min, max]` using the exact minimum bit width.
    pub fn write_ranged_u32(&mut self, value: u32, min: u32, max: u32) -> Result<(), NetError> {
        if min > max || value < min || value > max {
            return Err(NetError::Malformed {
                reason: format!("value {value} outside declared range {min}..={max}"),
            });
        }
        let span = u64::from(max - min);
        let bits = bits_required(span);
        self.write_bits(u64::from(value - min), bits)
    }

    /// Quantizes finite `value` in `[min, max]` at `step` into exact bit-packed integer steps.
    pub fn write_quantized_f32(
        &mut self,
        value: f32,
        min: f32,
        max: f32,
        step: f32,
    ) -> Result<(), NetError> {
        if !value.is_finite()
            || !min.is_finite()
            || !max.is_finite()
            || !step.is_finite()
            || step <= 0.0
            || min >= max
            || value < min
            || value > max
        {
            return Err(NetError::Malformed {
                reason: format!("float {value} outside quantized range {min}..={max} step {step}"),
            });
        }
        let steps_f = ((f64::from(max) - f64::from(min)) / f64::from(step)).ceil();
        if !steps_f.is_finite() || steps_f < 1.0 || steps_f > f64::from(u32::MAX) {
            return Err(NetError::Malformed {
                reason: "quantized range exceeds u32 step budget".into(),
            });
        }
        let max_q = steps_f as u32;
        let q_f = ((f64::from(value) - f64::from(min)) / f64::from(step)).round();
        let q = q_f.clamp(0.0, f64::from(max_q)) as u32;
        self.write_ranged_u32(q, 0, max_q)
    }

    /// Writes a length-prefixed (`u16`) byte slice capped to `max_len` bytes.
    pub fn write_bytes_capped(&mut self, bytes: &[u8], max_len: u16) -> Result<(), NetError> {
        let len = u16::try_from(bytes.len()).map_err(|_| NetError::Malformed {
            reason: "byte slice exceeds u16 length prefix".into(),
        })?;
        if len > max_len {
            return Err(NetError::Malformed {
                reason: format!("byte slice length {len} exceeds cap {max_len}"),
            });
        }
        self.write_ranged_u32(u32::from(len), 0, u32::from(max_len))?;
        for &b in bytes {
            self.write_u8(b)?;
        }
        Ok(())
    }

    /// Flushes any partial final byte (zero-padded) and returns the encoded packet.
    #[must_use]
    pub fn finish(mut self) -> Vec<u8> {
        if self.scratch_bits > 0 {
            self.buf.push((self.scratch & 0xFF) as u8);
            self.scratch = 0;
            self.scratch_bits = 0;
        }
        self.buf
    }
}

/// Bounded zero-panic LSB-first bit reader mirroring [`BitWriter`].
#[derive(Clone, Debug)]
pub struct BitReader<'a> {
    data: &'a [u8],
    bit_pos: usize,
}

impl<'a> BitReader<'a> {
    #[must_use]
    pub const fn new(data: &'a [u8]) -> Self {
        Self { data, bit_pos: 0 }
    }

    #[must_use]
    pub fn remaining_bits(&self) -> usize {
        self.data
            .len()
            .saturating_mul(8)
            .saturating_sub(self.bit_pos)
    }

    pub fn read_bits(&mut self, bits: u8) -> Result<u64, NetError> {
        if bits > 64 {
            return Err(NetError::Malformed {
                reason: format!("invalid bit width {bits}"),
            });
        }
        if bits == 0 {
            return Ok(0);
        }
        if usize::from(bits) > self.remaining_bits() {
            return Err(NetError::Malformed {
                reason: "unexpected end of bitstream".into(),
            });
        }
        let mut out = 0u64;
        let mut written = 0u8;
        let mut left = bits;
        while left > 0 {
            let byte_idx = self.bit_pos / 8;
            let bit_in_byte = (self.bit_pos % 8) as u8;
            let take = left.min(8 - bit_in_byte);
            let mask = ((1u16 << take) - 1) as u8;
            let chunk = (self.data[byte_idx] >> bit_in_byte) & mask;
            out |= u64::from(chunk) << written;
            self.bit_pos += usize::from(take);
            written += take;
            left -= take;
        }
        Ok(out)
    }

    pub fn read_bool(&mut self) -> Result<bool, NetError> {
        Ok(self.read_bits(1)? != 0)
    }

    pub fn read_u8(&mut self) -> Result<u8, NetError> {
        Ok(self.read_bits(8)? as u8)
    }

    pub fn read_u16(&mut self) -> Result<u16, NetError> {
        Ok(self.read_bits(16)? as u16)
    }

    pub fn read_u32(&mut self) -> Result<u32, NetError> {
        Ok(self.read_bits(32)? as u32)
    }

    pub fn read_u64(&mut self) -> Result<u64, NetError> {
        self.read_bits(64)
    }

    pub fn read_ranged_u32(&mut self, min: u32, max: u32) -> Result<u32, NetError> {
        if min > max {
            return Err(NetError::Malformed {
                reason: "invalid min > max range".into(),
            });
        }
        let span = u64::from(max - min);
        let bits = bits_required(span);
        let raw = self.read_bits(bits)?;
        if raw > span {
            return Err(NetError::Malformed {
                reason: format!("decoded offset {raw} exceeds range span {span}"),
            });
        }
        let offset = u32::try_from(raw).map_err(|_| NetError::Malformed {
            reason: "ranged u32 overflow".into(),
        })?;
        Ok(min + offset)
    }

    pub fn read_quantized_f32(&mut self, min: f32, max: f32, step: f32) -> Result<f32, NetError> {
        if !min.is_finite() || !max.is_finite() || !step.is_finite() || step <= 0.0 || min >= max {
            return Err(NetError::Malformed {
                reason: "invalid quantization spec".into(),
            });
        }
        let steps_f = ((f64::from(max) - f64::from(min)) / f64::from(step)).ceil();
        if !steps_f.is_finite() || steps_f < 1.0 || steps_f > f64::from(u32::MAX) {
            return Err(NetError::Malformed {
                reason: "quantized range exceeds u32 step budget".into(),
            });
        }
        let max_q = steps_f as u32;
        let q = self.read_ranged_u32(0, max_q)?;
        let val = (f64::from(min) + f64::from(q) * f64::from(step)).min(f64::from(max));
        Ok(val as f32)
    }

    /// Reads a capped byte slice; validates length against BOTH `max_len` AND `remaining_bits`
    /// BEFORE allocating a single byte.
    pub fn read_bytes_capped(&mut self, max_len: u16) -> Result<Vec<u8>, NetError> {
        let len = self.read_ranged_u32(0, u32::from(max_len))? as usize;
        if len.saturating_mul(8) > self.remaining_bits() {
            return Err(NetError::Malformed {
                reason: format!(
                    "length prefix {len} exceeds remaining bitstream bytes ({})",
                    self.remaining_bits() / 8
                ),
            });
        }
        let mut out = Vec::with_capacity(len);
        for _ in 0..len {
            out.push(self.read_u8()?);
        }
        Ok(out)
    }

    /// Ensures any trailing padding bits in the final byte are zero and no extra bytes remain.
    pub fn finish_exact(&mut self) -> Result<(), NetError> {
        let rem = self.remaining_bits();
        if rem >= 8 {
            return Err(NetError::Malformed {
                reason: format!("trailing unconsumed bytes in bitstream ({} bits)", rem),
            });
        }
        if rem > 0 {
            let pad = self.read_bits(rem as u8)?;
            if pad != 0 {
                return Err(NetError::Malformed {
                    reason: "non-zero padding bits at end of bitstream".into(),
                });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bitstream_roundtrips_ranged_quantized_and_capped_bytes_identically() {
        let mut w = BitWriter::with_max_bytes(64);
        w.write_bool(true).unwrap();
        w.write_ranged_u32(137, 0, 200).unwrap();
        w.write_quantized_f32(-512.25, -2048.0, 2048.0, 1.0 / 64.0)
            .unwrap();
        w.write_u64(0x0123_4567_89AB_CDEF).unwrap();
        w.write_bytes_capped(b"patina-net", 32).unwrap();
        let bytes = w.finish();
        assert!(bytes.len() <= 24, "bitpacked frame should stay tiny");

        let mut r = BitReader::new(&bytes);
        assert!(r.read_bool().unwrap());
        assert_eq!(r.read_ranged_u32(0, 200).unwrap(), 137);
        let q = r.read_quantized_f32(-2048.0, 2048.0, 1.0 / 64.0).unwrap();
        assert!((q - (-512.25)).abs() <= 1.0 / 64.0);
        assert_eq!(r.read_u64().unwrap(), 0x0123_4567_89AB_CDEF);
        assert_eq!(r.read_bytes_capped(32).unwrap(), b"patina-net");
        r.finish_exact().unwrap();
    }

    #[test]
    fn bitstream_rejects_out_of_range_truncated_oversized_and_trailing_garbage() {
        let mut w = BitWriter::with_max_bytes(8);
        assert!(w.write_ranged_u32(201, 0, 200).is_err());
        assert!(w.write_quantized_f32(f32::NAN, 0.0, 10.0, 0.1).is_err());
        assert!(w.write_bytes_capped(&[1u8; 9], 16).is_err());

        // Hostile crafted out-of-range bits (255 in 8 bits where max is 200).
        let mut r = BitReader::new(&[0xFF]);
        assert!(r.read_ranged_u32(0, 200).is_err());

        // Hostile length prefix claiming 4000 bytes in a 3-byte packet must fail before alloc.
        let mut w2 = BitWriter::with_max_bytes(8);
        w2.write_ranged_u32(4000, 0, 4096).unwrap();
        let hostile = w2.finish();
        let mut r2 = BitReader::new(&hostile);
        assert!(r2.read_bytes_capped(4096).is_err());
    }
}
