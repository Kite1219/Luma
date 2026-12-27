use std::{
    fs::File,
    io::{self, BufReader, Read, Seek, SeekFrom},
    path::Path,
};
use zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
use zune_jpeg::JpegDecoder;

pub const LIMIT: usize = 2 * 1024 * 1024;
pub const MAGIC: &[u8; 8] = b"LUMA002\n";
pub const START: u64 = 24;
pub fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}
fn number(input: &mut impl Read) -> io::Result<u32> {
    let mut data = [0; 4];
    input.read_exact(&mut data)?;
    Ok(u32::from_le_bytes(data))
}

// Cache header: magic, width, band height, band count, fps (little-endian u32).
// Frame: payload length, duration in ticks, then length-prefixed JPEG bands.
// Only the current band needs to be resident. The next offset skips whole frames.
pub struct Clip {
    input: BufReader<File>,
    end: u64,
    current: u64,
    next: u64,
    left: u32,
    pub width: usize,
    pub height: usize,
    pub count: usize,
    pub fps: u32,
    pub tick: u32,
    packet: Vec<u8>,
    pub pixels: Vec<u8>,
}
impl Clip {
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        let end = file.metadata()?.len();
        let mut input = BufReader::with_capacity(32768, file);
        let mut magic = [0; 8];
        input.read_exact(&mut magic)?;
        if &magic != MAGIC {
            return Err(invalid());
        }
        let width = number(&mut input)? as usize;
        let height = number(&mut input)? as usize;
        let count = number(&mut input)? as usize;
        let fps = number(&mut input)?;
        if !(4..=3840).contains(&width)
            || !width.is_multiple_of(4)
            || !(2..=512).contains(&height)
            || !(1..=64).contains(&count)
            || height * count > 3840
            || width * height > 450000
            || !matches!(fps, 15 | 24 | 30)
        {
            return Err(invalid());
        }
        let mut clip = Self {
            input,
            end,
            tick: 0,
            current: START,
            next: START,
            left: 0,
            width,
            height,
            count,
            fps,
            packet: vec![],
            pixels: vec![],
        };
        clip.advance()?;
        clip.draw(|_, _| {})?;
        Ok(clip)
    }
    pub fn release(&mut self) {
        self.packet = Vec::new();
        self.pixels = Vec::new();
    }
    pub fn has_buffers(&self) -> bool {
        self.pixels.capacity() > 0 || self.packet.capacity() > 0
    }
    pub fn advance(&mut self) -> io::Result<bool> {
        self.tick = self.tick.saturating_add(1);
        if self.left > 0 {
            self.left -= 1;
            return Ok(false);
        }
        let offset = if self.next == self.end {
            START
        } else {
            self.next
        };
        // Keep the reader's look-ahead across sequential frames.
        if self.input.stream_position()? != offset {
            self.input.seek(SeekFrom::Start(offset))?;
        }
        let size = number(&mut self.input)? as u64;
        let duration = number(&mut self.input)?;
        if size == 0
            || size > (LIMIT as u64 + 4) * self.count as u64
            || !(1..=1800).contains(&duration)
            || offset + 8 + size > self.end
        {
            return Err(invalid());
        }
        if offset == START {
            self.tick = 0;
        }
        self.current = offset;
        self.next = offset + 8 + size;
        self.left = duration - 1;
        Ok(true)
    }
    pub fn draw(&mut self, mut paint: impl FnMut(usize, &[u8])) -> io::Result<()> {
        let mut pos = self.current + 8;
        if self.input.stream_position()? != pos {
            self.input.seek(SeekFrom::Start(pos))?;
        }
        for i in 0..self.count {
            let len = number(&mut self.input)? as usize;
            pos += 4 + len as u64;
            if len == 0 || len > LIMIT || pos > self.next {
                return Err(invalid());
            }
            self.packet.resize(len, 0);
            self.input.read_exact(&mut self.packet)?;
            let options = DecoderOptions::default()
                .set_max_width(self.width)
                .set_max_height(self.height)
                .jpeg_set_out_colorspace(ColorSpace::BGR);
            let mut jpeg = JpegDecoder::new_with_options(ZCursor::new(&self.packet), options);
            jpeg.decode_headers().map_err(|_| invalid())?;
            let size = self.width * self.height * 3;
            if jpeg.dimensions() != Some((self.width, self.height))
                || jpeg.output_buffer_size() != Some(size)
            {
                return Err(invalid());
            }
            self.pixels.resize(size, 0);
            jpeg.decode_into(&mut self.pixels).map_err(|_| invalid())?;
            paint(i, &self.pixels);
        }
        if pos != self.next {
            return Err(invalid());
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loop_and_release() {
        let mut a = Clip::open(Path::new("Moonrise.luma")).unwrap();
        let first = a.pixels.clone();
        a.release();
        assert_eq!(a.pixels.capacity() + a.packet.capacity(), 0);
        a.draw(|_, _| {}).unwrap();
        assert_eq!(first, a.pixels);
        a.advance().unwrap();
        a.draw(|_, _| {}).unwrap();
        assert_ne!(first, a.pixels);
        for _ in 1..120 {
            a.advance().unwrap();
            a.draw(|_, _| {}).unwrap();
        }
        assert_eq!(first, a.pixels);
        assert_eq!(a.current, START);
    }
    #[test]
    fn reject_wrong_format() {
        assert!(Clip::open(Path::new("Cargo.toml")).is_err())
    }
}
