//! Answers Android's sensor service, which asks the host for sensors while booting.
use std::io::{Read, Write};

/// Says that there are no sensors. Without an answer, boot never finishes.
pub fn serve(mut from_guest: impl Read, mut to_guest: impl Write) {
    let mut head = [0u8; 8];
    while from_guest.read_exact(&mut head).is_ok() {
        let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        let mut body = vec![0u8; len.min(65536)];
        if from_guest.read_exact(&mut body).is_err() {
            break;
        }
        if body.starts_with(b"list-sensors") {
            let mut reply = head[..4].to_vec();
            reply.extend(1u32.to_le_bytes());
            reply.push(b'0');
            let _ = to_guest.write_all(&reply).and_then(|()| to_guest.flush());
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn reports_no_sensors() {
        let mut ask = [7u32.to_le_bytes(), 13u32.to_le_bytes()].concat();
        ask.extend(b"list-sensors\0");
        let mut answer = Vec::new();
        super::serve(&ask[..], &mut answer);
        assert_eq!(answer, b"\x07\0\0\0\x01\0\0\x000");
    }
}
