//! An original dedicated server's Sys_Error logs first, then dies on its deliberate NULL store.

use std::process::Command;

#[test]
fn a_boot_sys_error_keeps_reference_sigsegv_status() {
    let game = std::env::temp_dir().join(format!("tinyhlds-fatal-exit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&game);
    std::fs::create_dir_all(&game).expect("game directory");

    let output = Command::new(env!("CARGO_BIN_EXE_tinyhlds"))
        .args(["-game", game.to_str().unwrap(), "+ip", "127.0.0.1"])
        .output()
        .expect("run dedicated server");

    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(output.status.signal(), Some(libc::SIGSEGV));
    }
    // Windows has no signal to die by.
    #[cfg(not(unix))]
    assert_eq!(output.status.code(), Some(255));
    assert!(String::from_utf8_lossy(&output.stdout)
        .contains("FATAL ERROR (shutting down): W_LoadWadFile: couldn't load gfx.wad"));
    let _ = std::fs::remove_dir_all(game);
}
