use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::{Mutex, PoisonError};

pub const OUT: u8 = 0;
pub const ERROR: u8 = 1;
pub const EXIT: u8 = 2;
pub const END: u8 = 3;
pub const PING: u8 = 4;
pub const REFUSED: u8 = 5;
pub const CONFIRMED: u8 = 6;

pub struct Sender(Mutex<TcpStream>);

impl Sender {
    pub fn new(stream: &TcpStream) -> Self {
        Self(Mutex::new(stream.try_clone().unwrap()))
    }

    pub fn send(&self, kind: u8, content: &[u8]) -> io::Result<()> {
        let mut frame = vec![kind];
        frame.extend((content.len() as u32).to_le_bytes());
        frame.extend(content);
        let mut stream = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        stream.write_all(&frame)
    }

    pub fn copy(&self, mut from: impl Read, kind: u8) -> io::Result<()> {
        let mut piece = [0; 32 << 10];
        while let Ok(count @ 1..) = from.read(&mut piece) {
            self.send(kind, &piece[..count])?;
        }
        Ok(())
    }
}

pub fn receive(stream: &mut TcpStream) -> io::Result<(u8, Vec<u8>)> {
    let mut head = [0; 5];
    stream.read_exact(&mut head)?;
    let length = u32::from_le_bytes(head[1..].try_into().unwrap());
    let mut content = vec![0; length as usize];
    stream.read_exact(&mut content)?;
    Ok((head[0], content))
}

pub fn line(stream: &mut TcpStream) -> io::Result<String> {
    let mut line = Vec::new();
    let mut byte = [0];
    loop {
        stream.read_exact(&mut byte)?;
        match byte[0] {
            b'\n' => return Ok(String::from_utf8_lossy(&line).into_owned()),
            byte => line.push(byte),
        }
    }
}
