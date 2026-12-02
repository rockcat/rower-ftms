// SPDX-License-Identifier: GPL-3.0-or-later
use crate::data::Rower;
use std::{
    io::{self, Write},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

const REGISTERS: &[(&str, char)] = &[
    ("055", 'D'),
    ("140", 'D'),
    ("1A9", 'S'),
    ("14A", 'D'),
    ("08A", 'T'),
    ("1E1", 'S'),
    ("1E2", 'S'),
    ("1E3", 'S'),
    ("1A0", 'S'),
];

fn discover() -> Result<Option<String>, String> {
    let ports = serialport::available_ports().map_err(|e| format!("serial discovery: {e}"))?;
    let matches: Vec<_> = ports
        .into_iter()
        .filter(|port| {
            matches!(&port.port_type, serialport::SerialPortType::UsbPort(usb)
            if usb.vid == 0x04d8 && usb.pid == 0x000a)
        })
        .collect();
    match matches.as_slice() {
        [] => Ok(None),
        [port] => Ok(Some(port.port_name.clone())),
        _ => Err("multiple matching USB devices; select one with --port".into()),
    }
}

fn read_lines(
    port: &mut dyn serialport::SerialPort,
    buffer: &mut Vec<u8>,
) -> io::Result<Vec<String>> {
    let mut bytes = [0; 512];
    match port.read(&mut bytes) {
        Ok(0) => {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "serial port closed",
            ))
        }
        Ok(n) => buffer.extend_from_slice(&bytes[..n]),
        Err(e) if e.kind() == io::ErrorKind::TimedOut => {}
        Err(e) => return Err(e),
    }
    let mut lines = Vec::new();
    while let Some(end) = buffer.iter().position(|&b| b == b'\n') {
        let line: Vec<_> = buffer.drain(..=end).collect();
        if let Ok(line) = std::str::from_utf8(&line) {
            lines.push(line.trim().to_owned());
        }
    }
    if buffer.len() > 4096 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "serial line exceeds 4096 bytes",
        ));
    }
    Ok(lines)
}

fn session(path: &str, state: &Arc<Mutex<Rower>>) -> Result<(), Box<dyn std::error::Error>> {
    let mut port = serialport::new(path, 19200)
        .timeout(Duration::from_millis(25))
        .open()?;
    port.write_all(b"USB\r\n")?;
    let mut buffer = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if read_lines(&mut *port, &mut buffer)?
            .iter()
            .any(|line| line == "_WR_")
        {
            break;
        }
        if Instant::now() >= deadline {
            return Err("device did not respond to USB handshake".into());
        }
    }
    {
        let mut rower = state.lock().expect("rower state poisoned");
        *rower = Rower::default();
        rower.connected = true;
    }
    eprintln!("S4 connected: {path}");
    let mut last_reply = Instant::now();
    loop {
        for &(address, size) in REGISTERS {
            for command in [format!("IR{size}{address}\r\n"), "IRD088\r\n".to_string()] {
                port.write_all(command.as_bytes())?;
                thread::sleep(Duration::from_millis(25));
                for line in read_lines(&mut *port, &mut buffer)? {
                    if line.starts_with("ID") {
                        last_reply = Instant::now();
                        state
                            .lock()
                            .expect("rower state poisoned")
                            .parse(&line, last_reply);
                    }
                }
                if last_reply.elapsed() > Duration::from_secs(5) {
                    return Err("no register replies from S4 for 5 seconds".into());
                }
            }
        }
    }
}

pub fn run(port: Option<String>, state: Arc<Mutex<Rower>>) {
    let mut previous = String::new();
    loop {
        let found = match &port {
            Some(path) => Ok(Some(path.clone())),
            None => discover(),
        };
        let result = match found {
            Ok(Some(path)) => session(&path, &state).map_err(|e| e.to_string()),
            Ok(None) => Err("waiting for S4 USB device (04d8:000a)".into()),
            Err(e) => Err(e),
        };
        state.lock().expect("rower state poisoned").connected = false;
        if let Err(message) = result {
            if message != previous {
                eprintln!("{message}; retrying in 3 seconds");
                previous = message;
            }
        }
        thread::sleep(Duration::from_secs(3));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        process::{Command, Stdio},
        sync::mpsc,
    };

    #[test]
    fn talks_to_s4_simulator_and_detects_disconnect() {
        let directory =
            std::env::temp_dir().join(format!("rower-ftms-test-{}", std::process::id()));
        std::fs::create_dir(&directory).expect("create test directory");
        let link = directory.join("s4sim");
        let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("s4sim.py");
        let mut simulator = Command::new("python3")
            .arg(script)
            .arg(&link)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start s4sim");
        let state = Arc::new(Mutex::new(Rower::default()));
        let state_for_thread = state.clone();
        let path = link.to_string_lossy().into_owned();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !link.exists() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(25));
        }
        let (sender, receiver) = mpsc::channel();
        let worker = thread::spawn(move || {
            let result = session(&path, &state_for_thread).map_err(|e| e.to_string());
            sender.send(result).expect("test receiver");
        });
        while Instant::now() < deadline {
            if state.lock().expect("state").active(Instant::now()) {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        let active = state.lock().expect("state").active(Instant::now());
        simulator.kill().expect("stop simulator");
        simulator.wait().expect("reap simulator");
        let result = receiver.recv_timeout(Duration::from_secs(7));
        if link.is_symlink() {
            std::fs::remove_file(&link).expect("remove simulator link");
        }
        std::fs::remove_dir(&directory).expect("remove test directory");
        assert!(active, "simulator did not produce strokes");
        assert!(result.expect("serial session did not stop").is_err());
        worker.join().expect("serial worker");
    }
}
