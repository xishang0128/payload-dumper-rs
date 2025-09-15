use std::io::Result;

fn main() -> Result<()> {
    // Generate protobuf Rust code from the proto file
    let mut config = prost_build::Config::new();
    
    // Add attributes to allow dead code for the generated structures
    config.type_attribute(".", "#[allow(dead_code)]");
    config.field_attribute(".", "#[allow(dead_code)]");
    
    config.compile_protos(&["src/proto/update_metadata.proto"], &["src/proto/"])?;
    Ok(())
}
