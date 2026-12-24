#![windows_subsystem = "windows"]

fn main() {
    whatwasthat::ui::run(std::env::args().skip(1).collect());
}
