//! CRC-32 (IEEE 802.3), as used by zip and PNG.
//!
//! Through crc32fast (already in the build for flate2): it uses the CPU's
//! CRC instructions, many times as fast as a byte-at-a-time table. Every
//! page and every book is checked with it while it is indexed and stored.

/// An incremental CRC-32.
#[derive(Clone, Debug, Default)]
pub struct Crc32(crc32fast::Hasher);

impl Crc32 {
    pub fn update(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }

    /// Goes on from a CRC `finish` gave for the bytes so far.
    pub fn resume(crc: u32) -> Self {
        Self(crc32fast::Hasher::new_with_initial(crc))
    }

    pub fn finish(&self) -> u32 {
        self.0.clone().finalize()
    }
}

pub fn checksum(bytes: &[u8]) -> u32 {
    crc32fast::hash(bytes)
}

#[cfg(test)]
mod tests {
    #[test]
    fn known_values() {
        assert_eq!(super::checksum(b""), 0);
        assert_eq!(super::checksum(b"123456789"), 0xCBF4_3926);
        let mut crc = super::Crc32::default();
        crc.update(b"1234");
        crc.update(b"56789");
        assert_eq!(crc.finish(), 0xCBF4_3926);
        let mut resumed = super::Crc32::resume(super::checksum(b"1234"));
        resumed.update(b"56789");
        assert_eq!(resumed.finish(), 0xCBF4_3926);
    }
}
