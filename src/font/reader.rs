//! Checked access to big-endian numbers.

pub(super) fn slice(data: &[u8], offset: usize, len: usize) -> Option<&[u8]> {
    data.get(offset..offset.checked_add(len)?)
}

pub(super) fn u16_at(data: &[u8], offset: usize) -> Option<u16> {
    let bytes = slice(data, offset, 2)?;
    Some(u16::from_be_bytes([bytes[0], bytes[1]]))
}

pub(super) fn i16_at(data: &[u8], offset: usize) -> Option<i16> {
    u16_at(data, offset).map(u16::cast_signed)
}

pub(super) fn u32_at(data: &[u8], offset: usize) -> Option<u32> {
    let bytes = slice(data, offset, 4)?;
    Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}
