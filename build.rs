use std::fs;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=src/flanterm_backends/fb.c");

    let source = fs::read_to_string("src/flanterm_backends/fb.c")
        .expect("failed to read the bundled framebuffer font source");
    let start_marker = "static const uint8_t builtin_font[] = {";
    let start = source.find(start_marker).expect("builtin font not found");
    let after = &source[start + start_marker.len()..];
    let end = after.find("\n};").expect("builtin font end not found");
    let body = &after[..end];

    let bytes: Vec<u8> = body
        .split(|ch: char| ch.is_ascii_whitespace() || ch == ',')
        .filter_map(|token| token.strip_prefix("0x"))
        .filter_map(|hex| u8::from_str_radix(hex, 16).ok())
        .collect();

    if bytes.len() != 256 * 16 {
        panic!("unexpected builtin font size: {}", bytes.len());
    }

    let mut output = String::from("const BUILTIN_FONT: [u8; 4096] = [\n");
    for (i, byte) in bytes.iter().enumerate() {
        if i % 16 == 0 {
            output.push_str("    ");
        }
        output.push_str(&format!("0x{byte:02x},"));
        if i % 16 == 15 {
            output.push('\n');
        } else {
            output.push(' ');
        }
    }
    output.push_str("];\n");

    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("builtin_font.rs");
    fs::write(out, output).expect("failed to write builtin font");
}
