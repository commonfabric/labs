fn main() {
    sums::log("whole");
    if std::env::var_os("SUMS_FAIL").is_some() {
        std::process::exit(1);
    }
}
