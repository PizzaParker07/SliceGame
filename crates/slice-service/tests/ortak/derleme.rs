//! Oxide'ın oyuna uyduğunu gösteren kimliği taşıyan sahte dosya.

/// En küçük biçimiyle bir .NET derlemesi.
pub fn assembly(id: u8) -> Vec<u8> {
    let mut out = vec![0; 0x200];
    let mut put = |at: usize, bytes: &[u8]| out[at..at + bytes.len()].copy_from_slice(bytes);
    put(0x3c, &0x40_u32.to_le_bytes());
    put(0x40, b"PE\0\0");
    put(0x46, &1_u16.to_le_bytes());
    put(0x54, &0xe0_u16.to_le_bytes());
    put(0x58, &0x10b_u16.to_le_bytes());
    put(0x58 + 96 + 112, &0x2000_u32.to_le_bytes());
    // Bölüm: 0x2000'den başlar, dosyada 0x160'ta durur.
    for (i, n) in [0xa0_u32, 0x2000, 0xa0, 0x160].into_iter().enumerate() {
        put(0x58 + 0xe0 + 8 + 4 * i, &n.to_le_bytes());
    }
    put(0x168, &0x2010_u32.to_le_bytes());
    put(0x170 + 12, &4_u32.to_le_bytes());
    put(0x170 + 22, &2_u16.to_le_bytes());
    put(0x188, &[0; 8]);
    put(0x190, b"#~\0\0");
    put(0x194, &0x40_u32.to_le_bytes());
    put(0x19c, b"#GUID\0\0\0");
    put(0x1b0, &[id; 16]);
    out
}
