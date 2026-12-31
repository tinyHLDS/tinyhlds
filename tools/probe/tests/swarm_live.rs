//! Live swarm test: four clients for five seconds against a running tinyhlds.
//! Ignored by default; it needs the server and the game folder's delta.lst.
//!
//!   tinyhlds --game GAME +ip 127.0.0.1 -port 27115 +map de_dust2 --run-for 30 &
//!   TINYHLDS_SWARM_SERVER=127.0.0.1:27115 \
//!   TINYHLDS_PROBE_DELTA_LST=GAME/delta.lst \
//!     cargo test -q -p probe --test swarm_live -- --ignored --nocapture

use std::process::Command;

#[test]
#[ignore = "live: needs a running tinyhlds; set TINYHLDS_SWARM_SERVER and TINYHLDS_PROBE_DELTA_LST"]
fn four_clients_sign_on_and_none_disconnects() {
    let Ok(server) = std::env::var("TINYHLDS_SWARM_SERVER") else {
        panic!("set TINYHLDS_SWARM_SERVER to the address of a running tinyhlds");
    };
    let out = Command::new(env!("CARGO_BIN_EXE_probe"))
        .args(["swarm", "4", "--server", &server, "--seconds", "5"])
        .output()
        .expect("run probe swarm");
    let text = String::from_utf8_lossy(&out.stdout);
    print!("{text}");
    assert!(
        out.status.success(),
        "probe swarm exited {}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        text.contains("signon_ok=4 failed=0 disconnected=0"),
        "every client must sign on and none may disconnect:\n{text}"
    );
}
