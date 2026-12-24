//! A small QR code maker (byte mode, medium error correction, versions 1–10: up to
//! 213 bytes), enough for the phone remote's address. Written from the QR code standard.

/// The code's modules (true = dark), row by row; None when the text is too long.
pub fn encode(text: &str) -> Option<Vec<Vec<bool>>> {
    // Per version (1–10) at level M: error-correction codewords per block, and the blocks
    // as (count, data codewords) groups.
    const EC: [usize; 10] = [10, 16, 26, 18, 24, 16, 18, 22, 22, 26];
    const BLOCKS: [[(usize, usize); 2]; 10] = [
        [(1, 16), (0, 0)],
        [(1, 28), (0, 0)],
        [(1, 44), (0, 0)],
        [(2, 32), (0, 0)],
        [(2, 43), (0, 0)],
        [(4, 27), (0, 0)],
        [(4, 31), (0, 0)],
        [(2, 38), (2, 39)],
        [(3, 36), (2, 37)],
        [(4, 43), (1, 44)],
    ];
    const ALIGN: [&[usize]; 10] = [&[], &[6, 18], &[6, 22], &[6, 26], &[6, 30], &[6, 34], &[6, 22, 38], &[6, 24, 42], &[6, 26, 46], &[6, 28, 50]];
    let bytes = text.as_bytes();
    let (v, blocks) = (1..=10).find_map(|v: usize| {
        let b = BLOCKS[v - 1];
        let cap = b[0].0 * b[0].1 + b[1].0 * b[1].1;
        let count_bits = if v < 10 { 8 } else { 16 };
        (4 + count_bits + 8 * bytes.len() <= cap * 8).then_some((v, b))
    })?;
    let capacity = blocks[0].0 * blocks[0].1 + blocks[1].0 * blocks[1].1;

    // The data bits: mode, length, bytes, terminator, padding.
    let mut bits: Vec<bool> = Vec::new();
    let put = |val: usize, n: usize, bits: &mut Vec<bool>| (0..n).rev().for_each(|i| bits.push((val >> i) & 1 == 1));
    put(0b0100, 4, &mut bits);
    put(bytes.len(), if v < 10 { 8 } else { 16 }, &mut bits);
    for &b in bytes {
        put(b as usize, 8, &mut bits);
    }
    let room = capacity * 8;
    let term = (room - bits.len()).min(4);
    put(0, term, &mut bits);
    let pad = (8 - bits.len() % 8) % 8;
    put(0, pad, &mut bits);
    let mut data: Vec<u8> = bits.chunks(8).map(|c| c.iter().fold(0u8, |a, &b| (a << 1) | b as u8)).collect();
    let mut fill = [0xEC, 0x11].into_iter().cycle();
    while data.len() < capacity {
        data.push(fill.next().unwrap());
    }

    // Split into blocks, add error correction, and interleave.
    let ec = EC[v - 1];
    let divisor = rs_divisor(ec);
    let mut parts: Vec<(&[u8], Vec<u8>)> = Vec::new();
    let mut at = 0;
    for &(count, len) in &blocks {
        for _ in 0..count {
            let d = &data[at..at + len];
            at += len;
            parts.push((d, rs_remainder(d, &divisor)));
        }
    }
    let mut words = Vec::new();
    let longest = parts.iter().map(|p| p.0.len()).max().unwrap_or(0);
    for i in 0..longest {
        words.extend(parts.iter().filter_map(|p| p.0.get(i)));
    }
    for i in 0..ec {
        words.extend(parts.iter().map(|p| p.1[i]));
    }

    // Draw the fixed patterns.
    let size = 17 + 4 * v;
    let mut m = Grid { size, dark: vec![vec![false; size]; size], fixed: vec![vec![false; size]; size] };
    for i in 0..size {
        m.set(6, i, i % 2 == 0);
        m.set(i, 6, i % 2 == 0);
    }
    for (cx, cy) in [(3, 3), (size - 4, 3), (3, size - 4)] {
        for dy in -4i32..=4 {
            for dx in -4i32..=4 {
                let (x, y) = (cx as i32 + dx, cy as i32 + dy);
                if (0..size as i32).contains(&x) && (0..size as i32).contains(&y) {
                    let d = dx.abs().max(dy.abs());
                    m.set(x as usize, y as usize, d != 2 && d != 4);
                }
            }
        }
    }
    let al = ALIGN[v - 1];
    for (i, &ax) in al.iter().enumerate() {
        for (j, &ay) in al.iter().enumerate() {
            let last = al.len() - 1;
            if (i == 0 && j == 0) || (i == 0 && j == last) || (i == last && j == 0) {
                continue;
            }
            for dy in -2i32..=2 {
                for dx in -2i32..=2 {
                    m.set((ax as i32 + dx) as usize, (ay as i32 + dy) as usize, dx.abs().max(dy.abs()) != 1);
                }
            }
        }
    }
    m.format(0); // reserve the format areas (redrawn with the chosen mask)
    if v >= 7 {
        let mut rem = v;
        for _ in 0..12 {
            rem = (rem << 1) ^ ((rem >> 11) * 0x1F25);
        }
        let vb = (v << 12) | rem;
        for i in 0..18 {
            let bit = (vb >> i) & 1 == 1;
            let (a, b) = (size - 11 + i % 3, i / 3);
            m.set(a, b, bit);
            m.set(b, a, bit);
        }
    }

    // Place the codewords in the zigzag.
    let mut i = 0;
    let mut right = size as i32 - 1;
    while right >= 1 {
        if right == 6 {
            right = 5;
        }
        for vert in 0..size {
            for j in 0..2 {
                let x = (right - j) as usize;
                let upward = (right + 1) & 2 == 0;
                let y = if upward { size - 1 - vert } else { vert };
                if !m.fixed[y][x] && i < words.len() * 8 {
                    m.dark[y][x] = (words[i >> 3] >> (7 - (i & 7))) & 1 == 1;
                    i += 1;
                }
            }
        }
        right -= 2;
    }

    // The mask with the lowest penalty.
    let best = (0..8)
        .min_by_key(|&mask| {
            let mut t = m.clone();
            t.mask(mask);
            t.format(mask);
            t.penalty()
        })
        .unwrap_or(0);
    m.mask(best);
    m.format(best);
    Some(m.dark)
}

/// The phone remote's link: its address, and the PIN after "#" (that part stays on the phone).
pub fn remote_link(url: &str, pin: Option<&str>) -> String {
    match pin.filter(|p| !p.is_empty()) {
        Some(p) => {
            let enc: String = p.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
            format!("{url}#pin={enc}")
        }
        None => url.to_string(),
    }
}

/// The code as an SVG (dark squares on white, with the usual quiet border).
pub fn svg(text: &str) -> Option<String> {
    let rows = encode(text)?;
    let n = rows.len() + 8;
    let mut path = String::new();
    for (y, row) in rows.iter().enumerate() {
        for (x, &d) in row.iter().enumerate() {
            if d {
                path.push_str(&format!("M{} {}h1v1h-1z", x + 4, y + 4));
            }
        }
    }
    Some(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {n} {n}\" shape-rendering=\"crispEdges\"><rect width=\"{n}\" height=\"{n}\" fill=\"#fff\"/><path d=\"{path}\" fill=\"#000\"/></svg>"
    ))
}

#[derive(Clone)]
struct Grid {
    size: usize,
    dark: Vec<Vec<bool>>,
    fixed: Vec<Vec<bool>>,
}

impl Grid {
    fn set(&mut self, x: usize, y: usize, dark: bool) {
        self.dark[y][x] = dark;
        self.fixed[y][x] = true;
    }

    /// The format bits (level M) for a mask, plus the always-dark module.
    fn format(&mut self, mask: usize) {
        let data = mask; // level M = 00
        let mut rem = data;
        for _ in 0..10 {
            rem = (rem << 1) ^ ((rem >> 9) * 0x537);
        }
        let bits = ((data << 10) | rem) ^ 0x5412;
        let bit = |i: usize| (bits >> i) & 1 == 1;
        let s = self.size;
        for i in 0..=5 {
            self.set(8, i, bit(i));
        }
        self.set(8, 7, bit(6));
        self.set(8, 8, bit(7));
        self.set(7, 8, bit(8));
        for i in 9..15 {
            self.set(14 - i, 8, bit(i));
        }
        for i in 0..8 {
            self.set(s - 1 - i, 8, bit(i));
        }
        for i in 8..15 {
            self.set(8, s - 15 + i, bit(i));
        }
        self.set(8, s - 8, true);
    }

    fn mask(&mut self, mask: usize) {
        for y in 0..self.size {
            for x in 0..self.size {
                let flip = match mask {
                    0 => (x + y) % 2 == 0,
                    1 => y % 2 == 0,
                    2 => x % 3 == 0,
                    3 => (x + y) % 3 == 0,
                    4 => (x / 3 + y / 2) % 2 == 0,
                    5 => x * y % 2 + x * y % 3 == 0,
                    6 => (x * y % 2 + x * y % 3) % 2 == 0,
                    _ => ((x + y) % 2 + x * y % 3) % 2 == 0,
                };
                if flip && !self.fixed[y][x] {
                    self.dark[y][x] = !self.dark[y][x];
                }
            }
        }
    }

    /// The standard's four penalty rules (lower reads better).
    fn penalty(&self) -> usize {
        let s = self.size;
        let at = |x: usize, y: usize, by_col: bool| if by_col { self.dark[x][y] } else { self.dark[y][x] };
        let mut p = 0;
        for by_col in [false, true] {
            for y in 0..s {
                let line: Vec<bool> = (0..s).map(|x| at(x, y, by_col)).collect();
                // Runs of five or more.
                let mut run = 1;
                for x in 1..=s {
                    if x < s && line[x] == line[x - 1] {
                        run += 1;
                    } else {
                        if run >= 5 {
                            p += run - 2;
                        }
                        run = 1;
                    }
                }
                // Finder-like patterns, with light space on either side (outside counts as light).
                let get = |i: i32| i >= 0 && (i as usize) < s && line[i as usize];
                for x in -4i32..s as i32 {
                    let core = [true, false, true, true, true, false, true];
                    if (0..7).all(|k| get(x + k) == core[k as usize]) {
                        let before = (1..=4).all(|k| !get(x - k));
                        let after = (7..11).all(|k| !get(x + k));
                        if before || after {
                            p += 40;
                        }
                    }
                }
            }
        }
        for y in 0..s - 1 {
            for x in 0..s - 1 {
                let c = self.dark[y][x];
                if c == self.dark[y][x + 1] && c == self.dark[y + 1][x] && c == self.dark[y + 1][x + 1] {
                    p += 3;
                }
            }
        }
        let dark = self.dark.iter().flatten().filter(|&&d| d).count();
        let total = s * s;
        let k = ((dark * 20).abs_diff(total * 10)).div_ceil(total).saturating_sub(1);
        p + k * 10
    }
}

fn gf_mul(x: u8, y: u8) -> u8 {
    let mut z: u32 = 0;
    for i in (0..8).rev() {
        z = (z << 1) ^ ((z >> 7) * 0x11D);
        z ^= ((y as u32 >> i) & 1) * x as u32;
    }
    z as u8
}

fn rs_divisor(degree: usize) -> Vec<u8> {
    let mut r = vec![0u8; degree];
    r[degree - 1] = 1;
    let mut root = 1u8;
    for _ in 0..degree {
        for j in 0..degree {
            r[j] = gf_mul(r[j], root);
            if j + 1 < degree {
                r[j] ^= r[j + 1];
            }
        }
        root = gf_mul(root, 2);
    }
    r
}

fn rs_remainder(data: &[u8], divisor: &[u8]) -> Vec<u8> {
    let mut r = vec![0u8; divisor.len()];
    for &b in data {
        let factor = b ^ r[0];
        r.remove(0);
        r.push(0);
        for (i, &c) in divisor.iter().enumerate() {
            r[i] ^= gf_mul(c, factor);
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pin_is_escaped_in_the_link() {
        assert_eq!(remote_link("http://a:1/", Some("12&3%")), "http://a:1/#pin=12%263%25");
        assert_eq!(remote_link("http://a:1/", None), "http://a:1/");
    }

    #[test]
    fn sizes_follow_the_length() {
        assert_eq!(encode("http://192.168.1.20:8090/#pin=1234").unwrap().len(), 29); // version 3
        assert_eq!(encode("a").unwrap().len(), 21);
        assert!(encode(&"x".repeat(214)).is_none());
        assert_eq!(encode(&"x".repeat(213)).unwrap().len(), 57);
    }

    #[test]
    fn error_correction_matches_the_standard_example() {
        // The standard's worked example (version 1-M, "01234567"): its 10 error-correction codewords.
        let data = [0x10, 0x20, 0x0C, 0x56, 0x61, 0x80, 0xEC, 0x11, 0xEC, 0x11, 0xEC, 0x11, 0xEC, 0x11, 0xEC, 0x11];
        assert_eq!(rs_remainder(&data, &rs_divisor(10)), [0xA5, 0x24, 0xD4, 0xC1, 0xED, 0x36, 0xC7, 0x87, 0x2C, 0x55]);
    }
}
