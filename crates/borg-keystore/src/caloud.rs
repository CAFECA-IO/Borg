//! Info: (20261228 - Luphia) CM-05. Only the fixed, host-authorized socket is reachable.
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;
use zeroize::Zeroizing;

pub const KIND: &str = "caloud-tpm-v1";
const SOCKET: &str = "/run/caloud-tpm/broker.sock";

pub fn request(op: u8, input: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
    let socket = UnixStream::connect(SOCKET).map_err(|_| "Caloud TPM unavailable")?;
    exchange(socket, op, input).map_err(|_| "Caloud TPM request rejected".into())
}

fn exchange(mut socket: UnixStream, op: u8, input: &[u8]) -> std::io::Result<Zeroizing<Vec<u8>>> {
    let invalid = || std::io::Error::from(std::io::ErrorKind::InvalidData);
    let (max_in, max_out) = match op {
        b'S' => (128, 8192),
        b'U' => (8192, 128),
        _ => return Err(invalid()),
    };
    if input.is_empty() || input.len() > max_in {
        return Err(invalid());
    }
    let timeout = Some(Duration::from_secs(10));
    socket.set_read_timeout(timeout)?;
    socket.set_write_timeout(timeout)?;
    socket.write_all(&[op, b' '])?;
    socket.write_all(Zeroizing::new(hex::encode(input)).as_bytes())?;
    socket.write_all(b"\n")?;
    let mut line = Zeroizing::new(Vec::new());
    BufReader::new(socket.take(2 * max_out + 1)).read_until(b'\n', &mut line)?;
    if line.pop() != Some(b'\n') || line.is_empty() {
        return Err(invalid());
    }
    Ok(Zeroizing::new(hex::decode(&*line).map_err(|_| invalid())?))
}

#[test]
fn bounded_response_and_denial() {
    for (reply, ok) in [
        (b"0102\n".to_vec(), true),
        (vec![], false),
        (b"01".to_vec(), false),
        (b"ERR\n".to_vec(), false),
        ([vec![b'0'; 258], vec![10]].concat(), false),
    ] {
        let (a, mut b) = UnixStream::pair().unwrap();
        // Info: (20261228 - Luphia) CM-05. Read the request before Linux resets an oversized reply.
        let broker = std::thread::spawn(move || {
            b.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut wire = Vec::new();
            BufReader::new(&mut b).read_until(b'\n', &mut wire).unwrap();
            assert_eq!(wire, b"U 626c6f62\n");
            b.write_all(&reply).unwrap();
        });
        assert_eq!(exchange(a, b'U', b"blob").is_ok(), ok);
        broker.join().unwrap();
    }
}
