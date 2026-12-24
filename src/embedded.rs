/// A file stored inside the script, from `[Fonts]` or `[Graphics]`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EmbeddedFile {
    /// The file name as written in the script.
    pub name: String,
    /// The decoded contents.
    pub data: Vec<u8>,
}

/// Whether every character of the line could be encoded file data.
pub(crate) fn is_data(line: &str) -> bool {
    line.bytes().all(|b| (33..=96).contains(&b))
}

/// Collects the lines of one embedded file and decodes them as they come.
///
/// Each character carries six bits, offset by 33, most significant first.
#[derive(Default)]
pub(crate) struct Decoder {
    file: EmbeddedFile,
    bits: u32,
    count: u32,
}

impl Decoder {
    pub(crate) fn new(name: &str) -> Self {
        Self {
            file: EmbeddedFile {
                name: name.to_owned(),
                data: Vec::new(),
            },
            ..Self::default()
        }
    }

    pub(crate) fn push_line(&mut self, line: &str) {
        for b in line.bytes().filter(|b| (33..=96).contains(b)) {
            self.bits = (self.bits << 6) | u32::from(b - 33);
            self.count += 6;
            if self.count >= 8 {
                self.count -= 8;
                self.file.data.push((self.bits >> self.count) as u8);
                self.bits &= (1 << self.count) - 1;
            }
        }
    }

    pub(crate) fn finish(self) -> EmbeddedFile {
        self.file
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(data: &[u8]) -> String {
        let mut out = String::new();
        for chunk in data.chunks(3) {
            let mut bytes = [0; 4];
            bytes[1..=chunk.len()].copy_from_slice(chunk);
            let value = u32::from_be_bytes(bytes);
            for i in 0..=chunk.len() {
                out.push(char::from(((value >> (18 - 6 * i)) & 63) as u8 + 33));
            }
        }
        out
    }

    #[test]
    fn known_value() {
        let mut decoder = Decoder::new("a");
        // 0x00 0x01 0x00 is how TrueType files begin.
        decoder.push_line("!!%!");
        assert_eq!(decoder.finish().data, [0, 1, 0]);
    }

    #[test]
    fn every_length_survives_any_line_split() {
        for len in 0..70usize {
            let data: Vec<u8> = (0..len).map(|i| (i * 37 + len) as u8).collect();
            let text = encode(&data);
            let mut decoder = Decoder::new("a");
            for i in (0..text.len()).step_by(7) {
                decoder.push_line(&text[i..text.len().min(i + 7)]);
            }
            assert_eq!(decoder.finish().data, data);
        }
    }
}
