# Flanterm

A small, allocation-based Rust terminal emulator with a framebuffer backend.
The crate is `no_std` compatible and uses `alloc`.

## Quick start

```rust
use flanterm::framebuffer::{FramebufferConfig, FramebufferTerminal};

let mut pixels = vec![0u32; 640 * 480];
let mut config = FramebufferConfig::default();
config.pitch = 640 * 4;

let mut terminal = FramebufferTerminal::new(&mut pixels, 640, 480, config)
    .expect("valid framebuffer");

terminal.write_str("Hello world\n");
let (columns, rows) = terminal.dimensions();
```

For a `no_std` target, provide an allocator and construct the framebuffer
from an existing pixel slice.
