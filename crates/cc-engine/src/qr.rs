//! Zero-dependency, `#![forbid(unsafe_code)]` ISO/IEC 18004 Byte-mode QR Code (ECC Level L,
//! Versions 1..=20, up to 858 bytes) and compact UTF-8 half-block terminal renderer (`S-04`).

/// Version capacities for ECC Level L (Byte mode, single/multi-block RS parameters).
/// Tuple: `(version, total_codewords, ec_per_block, g1_blocks, g1_data_cw, g2_blocks, g2_data_cw, alignment_centers)`
#[derive(Clone, Copy)]
struct QrVersionSpec {
    version: usize,
    ec_per_block: usize,
    g1_blocks: usize,
    g1_data: usize,
    g2_blocks: usize,
    g2_data: usize,
    align: &'static [usize],
}

impl QrVersionSpec {
    const fn size(self) -> usize {
        self.version * 4 + 17
    }

    const fn total_data_codewords(self) -> usize {
        self.g1_blocks * self.g1_data + self.g2_blocks * self.g2_data
    }

    /// Maximum byte payload length in Byte mode (4-bit mode + 8/16-bit count + payload).
    const fn max_byte_payload(self) -> usize {
        let count_bits = if self.version <= 9 { 8 } else { 16 };
        let overhead_bits = 4 + count_bits;
        let total_bits = self.total_data_codewords() * 8;
        (total_bits - overhead_bits) / 8
    }
}

const VERSION_SPECS: &[QrVersionSpec] = &[
    QrVersionSpec { version: 1, ec_per_block: 7, g1_blocks: 1, g1_data: 19, g2_blocks: 0, g2_data: 0, align: &[] },
    QrVersionSpec { version: 2, ec_per_block: 10, g1_blocks: 1, g1_data: 34, g2_blocks: 0, g2_data: 0, align: &[6, 18] },
    QrVersionSpec { version: 3, ec_per_block: 15, g1_blocks: 1, g1_data: 55, g2_blocks: 0, g2_data: 0, align: &[6, 22] },
    QrVersionSpec { version: 4, ec_per_block: 20, g1_blocks: 1, g1_data: 80, g2_blocks: 0, g2_data: 0, align: &[6, 26] },
    QrVersionSpec { version: 5, ec_per_block: 26, g1_blocks: 1, g1_data: 108, g2_blocks: 0, g2_data: 0, align: &[6, 30] },
    QrVersionSpec { version: 6, ec_per_block: 18, g1_blocks: 2, g1_data: 68, g2_blocks: 0, g2_data: 0, align: &[6, 34] },
    QrVersionSpec { version: 7, ec_per_block: 20, g1_blocks: 2, g1_data: 78, g2_blocks: 0, g2_data: 0, align: &[6, 22, 38] },
    QrVersionSpec { version: 8, ec_per_block: 24, g1_blocks: 2, g1_data: 97, g2_blocks: 0, g2_data: 0, align: &[6, 24, 42] },
    QrVersionSpec { version: 9, ec_per_block: 30, g1_blocks: 2, g1_data: 116, g2_blocks: 0, g2_data: 0, align: &[6, 26, 46] },
    QrVersionSpec { version: 10, ec_per_block: 18, g1_blocks: 2, g1_data: 68, g2_blocks: 2, g2_data: 69, align: &[6, 28, 50] },
    QrVersionSpec { version: 11, ec_per_block: 20, g1_blocks: 4, g1_data: 81, g2_blocks: 0, g2_data: 0, align: &[6, 30, 54] },
    QrVersionSpec { version: 12, ec_per_block: 24, g1_blocks: 2, g1_data: 92, g2_blocks: 2, g2_data: 93, align: &[6, 32, 58] },
    QrVersionSpec { version: 13, ec_per_block: 26, g1_blocks: 4, g1_data: 107, g2_blocks: 0, g2_data: 0, align: &[6, 34, 62] },
    QrVersionSpec { version: 14, ec_per_block: 30, g1_blocks: 3, g1_data: 115, g2_blocks: 1, g2_data: 116, align: &[6, 26, 46, 66] },
    QrVersionSpec { version: 15, ec_per_block: 22, g1_blocks: 5, g1_data: 87, g2_blocks: 1, g2_data: 88, align: &[6, 26, 48, 70] },
    QrVersionSpec { version: 16, ec_per_block: 24, g1_blocks: 5, g1_data: 98, g2_blocks: 1, g2_data: 99, align: &[6, 26, 50, 74] },
    QrVersionSpec { version: 17, ec_per_block: 28, g1_blocks: 1, g1_data: 107, g2_blocks: 5, g2_data: 108, align: &[6, 30, 54, 78] },
    QrVersionSpec { version: 18, ec_per_block: 30, g1_blocks: 5, g1_data: 120, g2_blocks: 1, g2_data: 121, align: &[6, 30, 56, 82] },
    QrVersionSpec { version: 19, ec_per_block: 28, g1_blocks: 3, g1_data: 113, g2_blocks: 4, g2_data: 114, align: &[6, 30, 58, 86] },
    QrVersionSpec { version: 20, ec_per_block: 28, g1_blocks: 3, g1_data: 107, g2_blocks: 5, g2_data: 108, align: &[6, 34, 62, 90] },
];

/// Format bits for ECC Level L (`01`), Mask 0 (`000`) -> 15-bit BCH + mask `0x5412` = `0x77C4`.
const FORMAT_BITS_L_MASK0: u16 = 0x77C4;

/// 18-bit Golay version info strings for Versions 7..=20 (ISO/IEC 18004 Annex D).
const VERSION_INFO: &[(usize, u32)] = &[
    (7, 0x07C94),
    (8, 0x085BC),
    (9, 0x09A99),
    (10, 0x0A4D3),
    (11, 0x0BBF6),
    (12, 0x0C762),
    (13, 0x0D847),
    (14, 0x0E60D),
    (15, 0x0F928),
    (16, 0x10B78),
    (17, 0x1145D),
    (18, 0x12A17),
    (19, 0x13532),
    (20, 0x149A6),
];

/// Encoded boolean QR matrix (`true` = dark module).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrMatrix {
    pub version: usize,
    pub size: usize,
    pub modules: Vec<bool>,
}

impl QrMatrix {
    pub fn get(&self, x: usize, y: usize) -> bool {
        if x >= self.size || y >= self.size {
            return false;
        }
        self.modules
            .get(y.saturating_mul(self.size).saturating_add(x))
            .copied()
            .unwrap_or(false)
    }

    /// Renders a compact UTF-8 half-block QR string (`▀`, `▄`, `█`, ` `) with ISO/IEC 18004
    /// 4-module quiet zone in standard polarity (dark modules = solid blocks, light quiet zone = spaces).
    pub fn render_unicode(&self) -> String {
        self.render_unicode_with_polarity(false)
    }

    /// Renders the same 4-module quiet-zone QR code with inverted polarity for dark-only terminals.
    pub fn render_unicode_inverted(&self) -> String {
        self.render_unicode_with_polarity(true)
    }

    fn render_unicode_with_polarity(&self, invert: bool) -> String {
        let quiet = 4usize;
        let full = self.size + quiet * 2;
        let at = |x: usize, y: usize| -> bool {
            let dark = if x < quiet || y < quiet || x >= quiet + self.size || y >= quiet + self.size
            {
                false
            } else {
                self.get(x - quiet, y - quiet)
            };
            if invert { !dark } else { dark }
        };

        let mut out = String::new();
        let mut y = 0usize;
        while y < full {
            for x in 0..full {
                let top_filled = at(x, y);
                let bot_filled = if y + 1 < full { at(x, y + 1) } else { invert };
                let ch = match (top_filled, bot_filled) {
                    (true, true) => '█',
                    (true, false) => '▀',
                    (false, true) => '▄',
                    (false, false) => ' ',
                };
                out.push(ch);
            }
            out.push('\n');
            y += 2;
        }
        out
    }
}

/// Encodes arbitrary UTF-8 bytes (up to 858 bytes, QR v1..=20 ECC-L) into a scannable `QrMatrix`.
pub fn encode_qr_matrix(payload: &[u8]) -> Option<QrMatrix> {
    let spec = VERSION_SPECS
        .iter()
        .copied()
        .find(|s| payload.len() <= s.max_byte_payload())?;

    let data_codewords = build_byte_mode_codewords(payload, spec);
    let interleaved = interleave_with_ecc(&data_codewords, spec);

    let size = spec.size();
    let mut modules = vec![false; size * size];
    let mut is_function = vec![false; size * size];

    place_function_patterns(spec, &mut modules, &mut is_function);
    place_data_bits(size, &interleaved, &mut modules, &is_function);

    // Apply Mask 0: (row + col) % 2 == 0 on non-function modules
    for y in 0..size {
        for x in 0..size {
            let idx = y * size + x;
            if !is_function[idx] && (x + y).is_multiple_of(2) {
                modules[idx] = !modules[idx];
            }
        }
    }

    place_format_info(size, FORMAT_BITS_L_MASK0, &mut modules);
    if let Some(&(_, vbits)) = VERSION_INFO.iter().find(|&&(v, _)| v == spec.version) {
        place_version_info(size, vbits, &mut modules);
    }

    Some(QrMatrix {
        version: spec.version,
        size,
        modules,
    })
}

/// Convenience helper: encodes `payload` and renders a UTF-8 half-block terminal QR code.
pub fn render_terminal_qr(payload: &str) -> Option<String> {
    encode_qr_matrix(payload.as_bytes()).map(|m| m.render_unicode())
}

fn push_bits(bits: &mut Vec<bool>, value: u32, count: usize) {
    for shift in (0..count).rev() {
        bits.push(((value >> shift) & 1) != 0);
    }
}

fn build_byte_mode_codewords(payload: &[u8], spec: QrVersionSpec) -> Vec<u8> {
    let total_data_bytes = spec.total_data_codewords();
    let total_data_bits = total_data_bytes * 8;
    let mut bits = Vec::with_capacity(total_data_bits);

    // Mode indicator: Byte = 0100
    push_bits(&mut bits, 0b0100, 4);
    let count_bits = if spec.version <= 9 { 8 } else { 16 };
    push_bits(&mut bits, payload.len() as u32, count_bits);
    for &b in payload {
        push_bits(&mut bits, u32::from(b), 8);
    }

    // Terminator (up to 4 zero bits)
    let term = (total_data_bits - bits.len()).min(4);
    push_bits(&mut bits, 0, term);

    // Pad to byte boundary
    while !bits.len().is_multiple_of(8) {
        bits.push(false);
    }

    let mut out = Vec::with_capacity(total_data_bytes);
    for chunk in bits.chunks_exact(8) {
        let mut byte = 0u8;
        for &bit in chunk {
            byte = (byte << 1) | u8::from(bit);
        }
        out.push(byte);
    }

    let pad_bytes = [0xECu8, 0x11u8];
    let mut pad_idx = 0usize;
    while out.len() < total_data_bytes {
        out.push(pad_bytes[pad_idx % 2]);
        pad_idx += 1;
    }
    out
}

fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut acc = 0u8;
    for _ in 0..8 {
        if (b & 1) != 0 {
            acc ^= a;
        }
        let hi = (a & 0x80) != 0;
        a <<= 1;
        if hi {
            a ^= 0x1D; // x^8 + x^4 + x^3 + x^2 + 1 (0x11D)
        }
        b >>= 1;
    }
    acc
}

fn rs_generator_poly(degree: usize) -> Vec<u8> {
    let mut poly = vec![0u8; degree];
    poly[degree - 1] = 1;
    let mut root = 1u8;
    for _ in 0..degree {
        for j in 0..degree {
            poly[j] = gf_mul(poly[j], root);
            if j + 1 < degree {
                poly[j] ^= poly[j + 1];
            }
        }
        root = gf_mul(root, 0x02);
    }
    poly
}

fn rs_compute_ecc(data: &[u8], ec_len: usize) -> Vec<u8> {
    let generator = rs_generator_poly(ec_len);
    let mut rem = vec![0u8; ec_len];
    for &byte in data {
        let factor = byte ^ rem[0];
        rem.rotate_left(1);
        rem[ec_len - 1] = 0;
        for (r, &g) in rem.iter_mut().zip(generator.iter()) {
            *r ^= gf_mul(g, factor);
        }
    }
    rem
}

fn interleave_with_ecc(data: &[u8], spec: QrVersionSpec) -> Vec<u8> {
    let mut data_blocks: Vec<&[u8]> = Vec::with_capacity(spec.g1_blocks + spec.g2_blocks);
    let mut ec_blocks: Vec<Vec<u8>> = Vec::with_capacity(spec.g1_blocks + spec.g2_blocks);

    let mut offset = 0usize;
    for _ in 0..spec.g1_blocks {
        let slice = &data[offset..offset + spec.g1_data];
        offset += spec.g1_data;
        ec_blocks.push(rs_compute_ecc(slice, spec.ec_per_block));
        data_blocks.push(slice);
    }
    for _ in 0..spec.g2_blocks {
        let slice = &data[offset..offset + spec.g2_data];
        offset += spec.g2_data;
        ec_blocks.push(rs_compute_ecc(slice, spec.ec_per_block));
        data_blocks.push(slice);
    }

    let max_data_len = spec.g1_data.max(spec.g2_data);
    let mut result = Vec::with_capacity(
        spec.total_data_codewords() + (spec.g1_blocks + spec.g2_blocks) * spec.ec_per_block,
    );

    for i in 0..max_data_len {
        for block in &data_blocks {
            if i < block.len() {
                result.push(block[i]);
            }
        }
    }
    for i in 0..spec.ec_per_block {
        for ec in &ec_blocks {
            result.push(ec[i]);
        }
    }
    result
}

fn set_func(
    size: usize,
    x: isize,
    y: isize,
    dark: bool,
    modules: &mut [bool],
    is_function: &mut [bool],
) {
    if x < 0 || y < 0 || x >= size as isize || y >= size as isize {
        return;
    }
    let idx = (y as usize) * size + (x as usize);
    modules[idx] = dark;
    is_function[idx] = true;
}

fn draw_finder(
    size: usize,
    cx: isize,
    cy: isize,
    modules: &mut [bool],
    is_function: &mut [bool],
) {
    for dy in -4isize..=4 {
        for dx in -4isize..=4 {
            let dist = dx.abs().max(dy.abs());
            let dark = dist != 2 && dist != 4;
            set_func(size, cx + dx, cy + dy, dark, modules, is_function);
        }
    }
}

fn draw_alignment(
    size: usize,
    cx: isize,
    cy: isize,
    modules: &mut [bool],
    is_function: &mut [bool],
) {
    for dy in -2isize..=2 {
        for dx in -2isize..=2 {
            let dist = dx.abs().max(dy.abs());
            let dark = dist != 1;
            set_func(size, cx + dx, cy + dy, dark, modules, is_function);
        }
    }
}

fn place_function_patterns(spec: QrVersionSpec, modules: &mut [bool], is_function: &mut [bool]) {
    let size = spec.size();

    // Timing patterns
    for i in 0..size {
        let dark = i.is_multiple_of(2);
        set_func(size, 6, i as isize, dark, modules, is_function);
        set_func(size, i as isize, 6, dark, modules, is_function);
    }

    // 3 Finder patterns
    draw_finder(size, 3, 3, modules, is_function);
    draw_finder(size, (size - 4) as isize, 3, modules, is_function);
    draw_finder(size, 3, (size - 4) as isize, modules, is_function);

    // Alignment patterns
    let num_align = spec.align.len();
    for (i, &ay) in spec.align.iter().enumerate() {
        for (j, &ax) in spec.align.iter().enumerate() {
            let overlaps_finder = (i == 0 && (j == 0 || j + 1 == num_align))
                || (i + 1 == num_align && j == 0);
            if !overlaps_finder {
                draw_alignment(size, ax as isize, ay as isize, modules, is_function);
            }
        }
    }

    // Reserve format info strips + fixed dark module
    for i in 0..=5 {
        set_func(size, 8, i, false, modules, is_function);
        set_func(size, i, 8, false, modules, is_function);
    }
    set_func(size, 8, 7, false, modules, is_function);
    set_func(size, 8, 8, false, modules, is_function);
    set_func(size, 7, 8, false, modules, is_function);
    for i in 0..8 {
        set_func(size, (size - 1 - i) as isize, 8, false, modules, is_function);
    }
    for i in 0..7 {
        set_func(size, 8, (size - 1 - i) as isize, false, modules, is_function);
    }
    set_func(size, 8, (size - 8) as isize, true, modules, is_function);

    // Reserve version info strips (v >= 7)
    if spec.version >= 7 {
        for i in 0..6 {
            for j in 0..3 {
                set_func(
                    size,
                    (size - 11 + j) as isize,
                    i as isize,
                    false,
                    modules,
                    is_function,
                );
                set_func(
                    size,
                    i as isize,
                    (size - 11 + j) as isize,
                    false,
                    modules,
                    is_function,
                );
            }
        }
    }
}

fn place_data_bits(size: usize, codewords: &[u8], modules: &mut [bool], is_function: &[bool]) {
    let mut bit_idx = 0usize;
    let total_bits = codewords.len() * 8;

    let mut right = (size as isize) - 1;
    let mut upward = true;
    while right >= 1 {
        if right == 6 {
            right -= 1;
        }
        for step in 0..size {
            let y = if upward { size - 1 - step } else { step };
            for dx in 0..2 {
                let x = (right - dx) as usize;
                let idx = y * size + x;
                if !is_function[idx] {
                    let dark = if bit_idx < total_bits {
                        let cw = codewords[bit_idx / 8];
                        ((cw >> (7 - (bit_idx % 8))) & 1) != 0
                    } else {
                        false
                    };
                    modules[idx] = dark;
                    bit_idx += 1;
                }
            }
        }
        right -= 2;
        upward = !upward;
    }
}

fn place_format_info(size: usize, bits: u16, modules: &mut [bool]) {
    let bit = |i: usize| -> bool { ((bits >> i) & 1) != 0 };

    for i in 0..=5 {
        modules[i * size + 8] = bit(i);
    }
    modules[7 * size + 8] = bit(6);
    modules[8 * size + 8] = bit(7);
    modules[8 * size + 7] = bit(8);
    for i in 9..15 {
        modules[8 * size + (14 - i)] = bit(i);
    }

    for i in 0..8 {
        modules[8 * size + (size - 1 - i)] = bit(i);
    }
    for i in 8..15 {
        modules[(size - 15 + i) * size + 8] = bit(i);
    }
    modules[(size - 8) * size + 8] = true;
}

fn place_version_info(size: usize, vbits: u32, modules: &mut [bool]) {
    for i in 0..18 {
        let dark = ((vbits >> i) & 1) != 0;
        let a = size - 11 + (i % 3);
        let b = i / 3;
        modules[b * size + a] = dark;
        modules[a * size + b] = dark;
    }
}
