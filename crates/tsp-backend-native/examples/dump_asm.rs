fn main() {
    let path = std::env::args()
        .nth(1)
        .expect("usage: dump_asm <entry.tsp>");
    let assembly = tsp_backend_native::emit_project(".", &path).expect("emit failed");
    println!("{assembly}");
}
