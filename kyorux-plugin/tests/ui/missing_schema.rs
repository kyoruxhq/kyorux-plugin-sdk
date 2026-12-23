use kyorux_plugin::prelude::*;

#[plugin(name = "example", version = "1.0.0", priority = 1, schema = "missing.json")]
impl Plugin for Example {}

fn main() {}
