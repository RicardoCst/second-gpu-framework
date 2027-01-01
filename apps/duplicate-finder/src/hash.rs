//! Fingerprints files on the graphics card.

use std::{fs::File, io::Read, path::Path};

use second_gpu::{
    Context, Result,
    bytemuck::cast_slice_mut,
    compute::{Buffer, Compute, Program},
    gpu::Gpu,
};

pub type Print = [u32; 4];

const WORDS: usize = 1024;
/// Blocks sent at once, 16 MB.
const BLOCKS: usize = 4096;

pub struct Hasher {
    compute: Compute,
    program: Program,
    data: Buffer<u32>,
    prints: Buffer<Print>,
    memory: Vec<u32>,
}

/// What the shader does with one block. Also joins the prints of a file's blocks into one.
fn mix(words: &[u32]) -> Print {
    let mut h: [u32; 4] = [0x9368e53c, 0x2f6af274, 0x586dcd20, 0x8ff7cd62];
    const TIMES: [u32; 4] = [0x239b961b, 0xab0e9789, 0x38b34ae5, 0xa1e38b93];
    const PLUS: [u32; 4] = [0x561ccd1b, 0x0bcaa747, 0x96cd1c35, 0x32ac3b17];
    for four in words.chunks(4) {
        for i in 0..4 {
            h[i] = (h[i] ^ four[i].wrapping_mul(TIMES[i])).rotate_left(19 - 2 * i as u32).wrapping_add(h[(i + 1) % 4]);
        }
        for i in 0..4 {
            h[i] = h[i].wrapping_mul(5).wrapping_add(PLUS[i]);
        }
    }
    for x in &mut h {
        *x = (*x ^ *x >> 16).wrapping_mul(0x85ebca6b);
        *x = (*x ^ *x >> 13).wrapping_mul(0xc2b2ae35);
        *x ^= *x >> 16;
    }
    h[0] = h[0].wrapping_add(h[1]).wrapping_add(h[2]).wrapping_add(h[3]);
    [h[0], h[1].wrapping_add(h[0]), h[2].wrapping_add(h[0]), h[3].wrapping_add(h[0])]
}

/// Reads until the space is full or the file ends.
fn fill(file: &mut File, mut space: &mut [u8]) -> std::io::Result<usize> {
    let all = space.len();
    while !space.is_empty() {
        match file.read(space) {
            Ok(0) => break,
            Ok(n) => space = &mut space[n..],
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(all - space.len())
}

impl Hasher {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let compute = Compute::new(gpu)?;
        Ok(Self {
            program: compute.program(include_str!("hash.hlsl"))?,
            data: compute.empty(BLOCKS * WORDS)?,
            prints: compute.empty(BLOCKS)?,
            memory: vec![0; BLOCKS * WORDS],
            compute,
        })
    }

    /// Fingerprints a file, telling `progress` how many bytes it read. None if `progress` said to stop, or if the
    /// file can't be read.
    pub fn file(&mut self, path: &Path, progress: &mut dyn FnMut(usize) -> bool) -> Result<Option<Print>> {
        let Ok(mut file) = File::open(path) else { return Ok(None) };
        let mut prints: Vec<u32> = Vec::new();
        loop {
            let bytes: &mut [u8] = cast_slice_mut(&mut self.memory);
            let Ok(n) = fill(&mut file, bytes) else { return Ok(None) };
            if n > 0 {
                let blocks = n.div_ceil(WORDS * 4);
                bytes[n..blocks * WORDS * 4].fill(0);
                self.compute.write(&self.data, &self.memory[..blocks * WORDS])?;
                self.compute.run(&self.program, &(), &[&self.data], &[&self.prints], [blocks.div_ceil(64) as u32, 1, 1])?;
                prints.extend(self.compute.read_first(&self.prints, blocks).context("fingerprinting")?.as_flattened());
            }
            if !progress(n) {
                return Ok(None);
            }
            if n < BLOCKS * WORDS * 4 {
                return Ok(Some(mix(&prints)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use second_gpu::gpu;

    /// The card must do exactly what the processor does, also for files that don't fill a block or a round.
    #[test]
    fn card_and_processor_agree() {
        let card = gpu::choose(gpu::list().unwrap(), "").expect("a graphics card");
        let mut hasher = Hasher::new(&card).unwrap();
        let path = std::env::temp_dir().join(format!("duplicate-finder-{}", std::process::id()));
        for size in [1, 4096, 5000, (16 << 20) + 12345] {
            let mut x = 1u32;
            let mut bytes: Vec<u8> = (0..size)
                .map(|_| {
                    x = x.wrapping_mul(1664525).wrapping_add(1013904223);
                    (x >> 24) as u8
                })
                .collect();
            std::fs::write(&path, &bytes).unwrap();
            let mut read = 0;
            let print = hasher.file(&path, &mut |n| {
                read += n;
                true
            });
            assert_eq!(read, size);
            bytes.resize(size.next_multiple_of(4096), 0);
            let words: Vec<u32> = bytes.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect();
            let blocks: Vec<u32> = words.chunks(WORDS).flat_map(mix).collect();
            assert_eq!(print, Ok(Some(mix(&blocks))), "{size} bytes");
            // One changed bit at the end must change the print.
            std::fs::write(&path, { bytes.truncate(size); bytes[size - 1] ^= 1; bytes }).unwrap();
            assert_ne!(hasher.file(&path, &mut |_| true), print);
        }
        assert_eq!(hasher.file(&path, &mut |_| false), Ok(None));
        std::fs::remove_file(path).unwrap();
    }
}
