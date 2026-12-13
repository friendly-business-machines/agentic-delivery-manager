//! Explicit opt-in experiment; default builds/tests never contact Docker/models.
#[cfg(target_os = "linux")]
#[path = "support/pi_subscription_smoke_linux.rs"]
mod linux;
#[cfg(target_os = "linux")]
fn main() -> Result<(), String> {
    linux::run()
}
#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("The subscription Docker smoke requires an explicitly configured Linux host.");
}
