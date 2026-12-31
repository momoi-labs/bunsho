fn main() {
    // `sqlx::migrate!` embeds the directory, but Cargo only notices new files with this.
    println!("cargo:rerun-if-changed=../../migrations");
}
