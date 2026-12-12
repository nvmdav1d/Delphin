pub mod cwd;
pub mod graphics;
pub mod input;
pub mod osc;
pub mod palette;
pub mod pty;
pub mod terminal;
pub mod view;

pub use graphics::{
    GraphicsCommand, InlineImagePlacement, compute_frame_schedule, frame_index_at,
    is_supported_image_path, load_image_from_path, next_frame_wait_at,
};
pub use input::OptionAsMeta;
pub use osc::OscEvent;
pub use palette::{TerminalPalette, hex, hex_alpha, parse_hex_color};
pub use pty::{SpawnOptions, default_shell};
pub use terminal::{SearchMatch, Terminal, TerminalNotification, extract_url_at_col};
pub use view::{CursorStyleConfig, TerminalStyle, TerminalView};
