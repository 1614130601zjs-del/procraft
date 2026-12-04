//! Records: how an app and a plugin's code hand each other structured bytes on a door (a brush
//! engine's files, looks and strokes, a layer kind's items): fields one after another, each a
//! 16-bit id, a 32-bit length and that many bytes, little-endian. A reader passes over fields it
//! doesn't know, so either side may add fields.

/// A record being written: its fields one after another.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Record(Vec<u8>);

impl Record {
    /// A field `id` holding `bytes` (left out if they're more than a field holds).
    pub fn field(&mut self, id: u16, bytes: &[u8]) -> &mut Self {
        if let Ok(len) = u32::try_from(bytes.len()) {
            self.0.extend_from_slice(&id.to_le_bytes());
            self.0.extend_from_slice(&len.to_le_bytes());
            self.0.extend_from_slice(bytes);
        }
        self
    }

    /// A field `id` holding `values`, 32-bit floats.
    pub fn floats(&mut self, id: u16, values: &[f32]) -> &mut Self {
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.field(id, &bytes)
    }

    /// The record's bytes.
    pub fn bytes(self) -> Vec<u8> {
        self.0
    }
}

/// The fields of the record `bytes`, in order (id and bytes); none from one cut short on.
pub fn fields(bytes: &[u8]) -> impl Iterator<Item = (u16, &[u8])> {
    let mut rest = bytes;
    std::iter::from_fn(move || {
        let (head, after) = rest.split_at_checked(6)?;
        let id = u16::from_le_bytes([*head.first()?, *head.get(1)?]);
        let len = u32::from_le_bytes([*head.get(2)?, *head.get(3)?, *head.get(4)?, *head.get(5)?]) as usize;
        let (value, next) = after.split_at_checked(len)?;
        rest = next;
        Some((id, value))
    })
}

/// The first field `id` of `bytes`, if it has one.
pub fn field(bytes: &[u8], id: u16) -> Option<&[u8]> {
    fields(bytes).find(|(f, _)| *f == id).map(|(_, v)| v)
}

/// A field's value as a u32, little-endian.
pub fn u32_of(bytes: &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(*bytes.first_chunk::<4>()?))
}

/// A field's value as a u64, little-endian.
pub fn u64_of(bytes: &[u8]) -> Option<u64> {
    Some(u64::from_le_bytes(*bytes.first_chunk::<8>()?))
}

/// A field's value as a 32-bit float, if it is a number.
pub fn f32_of(bytes: &[u8]) -> Option<f32> {
    Some(f32::from_le_bytes(*bytes.first_chunk::<4>()?)).filter(|v| v.is_finite())
}

/// The 32-bit floats a field holds, as many as are whole.
pub fn floats_of(bytes: &[u8]) -> impl Iterator<Item = f32> + '_ {
    bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_reads_back_field_by_field_and_stops_at_one_cut_short() {
        let mut record = Record::default();
        record.field(1, b"name").floats(2, &[1.5, -2.0]).field(7, &9_u32.to_le_bytes());
        let bytes = record.bytes();
        let read: Vec<(u16, &[u8])> = fields(&bytes).collect();
        assert_eq!(read.len(), 3);
        assert_eq!(read.first(), Some(&(1, &b"name"[..])));
        assert_eq!(field(&bytes, 2).map(|v| floats_of(v).collect::<Vec<_>>()), Some(vec![1.5, -2.0]));
        assert_eq!(field(&bytes, 7).and_then(u32_of), Some(9));
        assert_eq!(field(&bytes, 3), None);
        // cut short in the last field: the two before it, not the last
        assert_eq!(fields(&bytes[..bytes.len() - 1]).count(), 2);
        assert_eq!(f32_of(&f32::NAN.to_le_bytes()), None);
        assert_eq!(u64_of(&7_u64.to_le_bytes()), Some(7));
    }
}
