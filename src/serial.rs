use serialport::SerialPort;
use std::io::{BufRead, BufReader, Write};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
use std::thread;
use std::time::{Duration, Instant};

/// Status updates from the serial streaming thread.
#[derive(Debug, Clone)]
pub enum SerialEvent {
    /// A line was sent and acknowledged.
    LineSent { line: String, line_number: u32, total: u32 },
    /// An error occurred.
    Error(String),
    /// Streaming is complete.
    Complete,
    /// Connection opened successfully.
    Connected,
    /// Connection closed.
    Disconnected,
    /// Raw response from printer.
    Response(String),
}

/// Strip inline ';' comments and surrounding whitespace from a G-code line.
pub fn strip_comment(line: &str) -> &str {
    line.split(';').next().unwrap_or("").trim()
}

fn is_ok_response(response: &str) -> bool {
    response == "ok" || response.starts_with("ok ")
}

/// Open a serial port to the printer.
pub fn open_port(port_name: &str, baud_rate: u32) -> anyhow::Result<Box<dyn SerialPort>> {
    let port = serialport::new(port_name, baud_rate)
        .timeout(Duration::from_millis(2000))
        .open()?;
    log::info!("Opened serial port {} at {} baud", port_name, baud_rate);
    Ok(port)
}

/// List available serial ports.
pub fn list_ports() -> Vec<String> {
    serialport::available_ports()
        .unwrap_or_default()
        .into_iter()
        .map(|p| p.port_name)
        .collect()
}

/// Stream G-code to the printer with Marlin ok handshake.
/// Runs in a background thread. Returns a receiver for status events.
/// The cancel flag allows the caller to abort streaming.
pub fn stream_gcode(
    mut port: Box<dyn SerialPort>,
    gcode: &str,
    cancel: Arc<AtomicBool>,
) -> Receiver<SerialEvent> {
    let (tx, rx) = mpsc::channel();

    let gcode = gcode.to_string();
    thread::spawn(move || {
        let _ = tx.send(SerialEvent::Connected);

        let lines: Vec<&str> = gcode.lines().collect();
        let total = lines.len() as u32;
        let mut line_number = 0u32;
        let mut reader = BufReader::new(port.try_clone().unwrap());

        // Wait for Marlin DTR boot reset (~2s) while respecting cancellation
        for _ in 0..20 {
            if cancel.load(Ordering::Relaxed) {
                let _ = tx.send(SerialEvent::Disconnected);
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }

        for line in lines {
            if cancel.load(Ordering::Relaxed) {
                let _ = tx.send(SerialEvent::Disconnected);
                return;
            }

            let clean = strip_comment(line);
            if clean.is_empty() {
                line_number += 1;
                let _ = tx.send(SerialEvent::LineSent {
                    line: line.to_string(),
                    line_number,
                    total,
                });
                continue;
            }

            // Send the cleaned command (no inline ';' comments, '\n' line ending)
            let cmd = format!("{}\n", clean);
            if let Err(e) = port.write_all(cmd.as_bytes()) {
                let _ = tx.send(SerialEvent::Error(format!("Write error: {}", e)));
                let _ = tx.send(SerialEvent::Disconnected);
                return;
            }
            if let Err(e) = port.flush() {
                let _ = tx.send(SerialEvent::Error(format!("Flush error: {}", e)));
                let _ = tx.send(SerialEvent::Disconnected);
                return;
            }

            // Wait for 'ok' acknowledgment (tolerates G28 homing / long moves up to 60s)
            let cmd_start = Instant::now();
            let mut ack = String::new();
            loop {
                if cancel.load(Ordering::Relaxed) {
                    let _ = tx.send(SerialEvent::Disconnected);
                    return;
                }
                ack.clear();
                match reader.read_line(&mut ack) {
                    Ok(0) => {
                        // EOF / disconnected
                        let _ = tx.send(SerialEvent::Error("Connection lost".to_string()));
                        let _ = tx.send(SerialEvent::Disconnected);
                        return;
                    }
                    Ok(_) => {
                        let response = ack.trim().to_string();
                        if !response.is_empty() {
                            let _ = tx.send(SerialEvent::Response(response.clone()));
                        }
                        if is_ok_response(&response) {
                            break;
                        }
                        if response.starts_with("echo:busy") {
                            continue;
                        }
                        if response.to_lowercase().contains("error") {
                            log::warn!("Marlin error: {}", response);
                        }
                    }
                    Err(e) => {
                        if e.kind() == std::io::ErrorKind::TimedOut {
                            if cancel.load(Ordering::Relaxed) {
                                let _ = tx.send(SerialEvent::Disconnected);
                                return;
                            }
                            if cmd_start.elapsed() < Duration::from_secs(60) {
                                continue;
                            }
                            let _ = tx.send(SerialEvent::Error(
                                "Timeout waiting for ok (>60s)".to_string(),
                            ));
                            let _ = tx.send(SerialEvent::Disconnected);
                            return;
                        }
                        let _ = tx.send(SerialEvent::Error(format!(
                            "Read error: {}",
                            e
                        )));
                        let _ = tx.send(SerialEvent::Disconnected);
                        return;
                    }
                }
            }

            line_number += 1;
            let _ = tx.send(SerialEvent::LineSent {
                line: clean.to_string(),
                line_number,
                total,
            });
        }

        let _ = tx.send(SerialEvent::Complete);
    });

    rx
}

/// Send a single G-code command and wait for ok.
pub fn send_command(port: &mut Box<dyn SerialPort>, command: &str) -> anyhow::Result<String> {
    let clean = strip_comment(command);
    if clean.is_empty() {
        return Ok("ok".to_string());
    }
    let cmd = format!("{}\n", clean);
    port.write_all(cmd.as_bytes())?;
    port.flush()?;

    let start = Instant::now();
    let mut reader = BufReader::new(port.as_mut());
    let mut response = String::new();
    loop {
        response.clear();
        match reader.read_line(&mut response) {
            Ok(0) => anyhow::bail!("Connection closed"),
            Ok(_) => {
                let trimmed = response.trim().to_string();
                if is_ok_response(&trimmed) {
                    return Ok(trimmed);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
                if start.elapsed() >= Duration::from_secs(60) {
                    anyhow::bail!("Timeout waiting for ok (>60s)");
                }
            }
            Err(e) => return Err(e.into()),
        }
    }
}

/// Send an immediate command (like emergency stop) without waiting.
pub fn send_immediate(port: &mut Box<dyn SerialPort>, command: &str) -> anyhow::Result<()> {
    let clean = strip_comment(command);
    if clean.is_empty() {
        return Ok(());
    }
    let cmd = format!("{}\n", clean);
    port.write_all(cmd.as_bytes())?;
    port.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_strip_comment_and_ok() {
        assert_eq!(strip_comment("  G1 X10 Y20 ; move "), "G1 X10 Y20");
        assert_eq!(strip_comment("; full comment"), "");
        assert_eq!(strip_comment("   "), "");
        assert!(is_ok_response("ok"));
        assert!(is_ok_response("ok N1 P15 B3"));
        assert!(!is_ok_response("echo:busy: processing"));
    }
}
