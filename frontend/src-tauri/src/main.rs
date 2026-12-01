// A GUI application, in every profile: no console window pops up next to the
// app. Logs go to `<data>/logs/resa-dms.log` instead (see `run`).
#![windows_subsystem = "windows"]

fn main() {
    resa_dms_desktop::run()
}
