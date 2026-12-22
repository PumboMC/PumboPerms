//! The parts of the Pumpkin plugin API this plugin uses (API 0.2 of Pumpkin
//! 0.3.0, Minecraft 26.4), and the conversion of replies into text components.

pub use pumpkin_plugin_api::command::{
    Arg, ArgumentType, Command, CommandNode, CommandSender, ConsumedArgs, StringType,
};
pub use pumpkin_plugin_api::command::{CommandError, CommandSuggestion, CommandSuggestions, SuggestionRequest};
pub use pumpkin_plugin_api::command_wit::CommandSenderType;
pub use pumpkin_plugin_api::commands::{CommandHandler, CommandSuggestionHandler};
pub use pumpkin_plugin_api::common::{NamedColor, RgbColor};
pub use pumpkin_plugin_api::events::{
    EventHandler, EventPriority, EventRef, PlayerChangeWorldEvent, PlayerCommandPreprocessEvent, PlayerJoinEvent,
    PlayerLeaveEvent, PlayerPermissionCheckEvent,
};
pub use pumpkin_plugin_api::logging::{LogLevel, log};
pub use pumpkin_plugin_api::permission::{Permission, PermissionDefault, PermissionLevel};
pub use pumpkin_plugin_api::text::TextComponent;
pub use pumpkin_plugin_api::uuid::Uuid;
pub use pumpkin_plugin_api::{Context, Player, Plugin, PluginMetadata, Server, ipc, permissions, scheduler};

use pumbo_common::rich::{Click, Segment, Text};
use pumbo_common::text::{Color, Named};

/// Pumpkin release and Minecraft version of this build.
const PUMPKIN: (&str, &str) = ("0.3.0", "26.4");

pub fn api_label() -> String {
    format!("Pumpkin {} (Minecraft {})", PUMPKIN.0, PUMPKIN.1)
}

pub fn info(msg: &str) {
    log(LogLevel::Info, msg);
}

pub fn warn(msg: &str) {
    log(LogLevel::Warn, msg);
}

pub fn error(msg: &str) {
    log(LogLevel::Error, msg);
}

pub fn level_of(level: PermissionLevel) -> u8 {
    match level {
        PermissionLevel::Zero => 0,
        PermissionLevel::One => 1,
        PermissionLevel::Two => 2,
        PermissionLevel::Three => 3,
        PermissionLevel::Four => 4,
    }
}

pub fn level_from(level: u8) -> PermissionLevel {
    match level {
        0 => PermissionLevel::Zero,
        1 => PermissionLevel::One,
        2 => PermissionLevel::Two,
        3 => PermissionLevel::Three,
        _ => PermissionLevel::Four,
    }
}

/// `xxxxxxxx-xxxx-...` in lowercase.
pub fn uuid_string(id: &Uuid) -> String {
    id.to_string()
}

/// Every node in Pumpkin's registry, its own and those of the plugins loaded now.
pub fn registered_nodes(server: &Server) -> Vec<String> {
    server.get_all_permissions().into_iter().map(|p| p.node).collect()
}

pub fn parse_uuid(s: &str) -> Option<Uuid> {
    let id = pumbo_common::id::Uuid::parse(s)?;
    let (high, low) = id.high_low();
    Some(Uuid { high, low })
}

fn named(n: Named) -> NamedColor {
    match n {
        Named::Black => NamedColor::Black,
        Named::DarkBlue => NamedColor::DarkBlue,
        Named::DarkGreen => NamedColor::DarkGreen,
        Named::DarkAqua => NamedColor::DarkAqua,
        Named::DarkRed => NamedColor::DarkRed,
        Named::DarkPurple => NamedColor::DarkPurple,
        Named::Gold => NamedColor::Gold,
        Named::Gray => NamedColor::Gray,
        Named::DarkGray => NamedColor::DarkGray,
        Named::Blue => NamedColor::Blue,
        Named::Green => NamedColor::Green,
        Named::Aqua => NamedColor::Aqua,
        Named::Red => NamedColor::Red,
        Named::LightPurple => NamedColor::LightPurple,
        Named::Yellow => NamedColor::Yellow,
        Named::White => NamedColor::White,
    }
}

/// One segment as a component. Text component methods take the component and
/// give it back (chaining). Segments are siblings under an unstyled root, so
/// only what is on is set.
fn segment(seg: &Segment) -> TextComponent {
    let mut c = TextComponent::text(&seg.text);
    match seg.style.color {
        Some(Color::Named(n)) => c = c.color_named(named(n)),
        Some(Color::Rgb(rgb)) => {
            let [_, r, g, b] = rgb.to_be_bytes();
            c = c.color_rgb(RgbColor { r, g, b });
        }
        None => {}
    }
    let st = seg.style;
    if st.bold {
        c = c.bold(true);
    }
    if st.italic {
        c = c.italic(true);
    }
    if st.underlined {
        c = c.underlined(true);
    }
    if st.strikethrough {
        c = c.strikethrough(true);
    }
    if st.obfuscated {
        c = c.obfuscated(true);
    }
    match &seg.click {
        Some(Click::Suggest(s)) => c = c.click_suggest_command(s),
        Some(Click::Run(s)) => c = c.click_run_command(s),
        Some(Click::Copy(s)) => c = c.click_copy_to_clipboard(s),
        Some(Click::Url(s)) => c = c.click_open_url(s),
        None => {}
    }
    if let Some(h) = &seg.hover {
        c = c.hover_show_text(component(h));
    }
    c
}

/// A reply as one chat message: lines joined by line breaks.
pub fn component(t: &Text) -> TextComponent {
    let mut root = TextComponent::text("");
    for (i, line) in t.lines.iter().enumerate() {
        if i > 0 {
            root = root.add_child(TextComponent::text("\n"));
        }
        for seg in &line.segments {
            root = root.add_child(segment(seg));
        }
    }
    root
}

/// Sends a reply to a command sender: components for players, plain text for
/// the console.
pub fn reply(sender: &CommandSender, t: &Text) {
    if t.is_empty() {
        return;
    }
    if sender.is_player() {
        sender.send_message(component(t));
    } else {
        sender.send_message(TextComponent::text(&t.plain()));
    }
}

pub fn tell(player: &Player, t: &Text) {
    if !t.is_empty() {
        player.send_system_message(component(t), false);
    }
}
