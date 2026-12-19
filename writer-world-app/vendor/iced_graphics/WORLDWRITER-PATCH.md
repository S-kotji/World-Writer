This directory preserves the crates.io iced_graphics 0.13.0 package; original crate SHA-256:
ba25a18cfa6d5cc160aca7e1b34f73ccdff21680fa8702168c09739767b6c66f.
Upstream: https://github.com/iced-rs/iced. MIT license and Fira Sans license included.
The only implementation change is in src/damage.rs: conservative full-window
repaint for non-finite damage rectangles and a total ordering for finite
repaint geometry. The regular clustering and clipping are unchanged.
Remove the path patch when moving to an upstream Iced with an equivalent fix.
