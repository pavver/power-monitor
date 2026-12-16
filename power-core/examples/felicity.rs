//! Talks to a Felicity battery's module (or an emulator) the way the
//! firmware does: `cargo run --example felicity -- HOST [join SSID PASSWORD]`.

use std::net::TcpStream;
use std::time::Duration;

use power_core::felicity;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let host = args.first().ok_or("HOST")?;
    let mut stream =
        TcpStream::connect((host.as_str(), felicity::PORT)).map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    let basic = felicity::ask(&mut stream, felicity::BASIC)?;
    println!("basic: {:?}", felicity::basic(&basic));
    let real = felicity::ask(&mut stream, felicity::REAL)?;
    println!("reading: {:?}", felicity::reading(&real));
    if let [_, join, ssid, password] = args.as_slice() {
        if join == "join" {
            felicity::join(&mut stream, ssid, password, 120)?;
            println!("joined to {ssid}");
        }
    }
    Ok(())
}
