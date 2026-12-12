//! One-off tool: renders `assets/rift.ico` from the SVGs in docs/icons/final.
//! 16-32 px come from rift-small.svg, 48-256 px from rift.svg.
//! Run: `cargo run --features icon-tool --example make_icon`
use resvg::{tiny_skia, usvg};

fn render(svg: &str, size: u32) -> ico::IconImage {
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default(), &usvg::Resolvers::default())
        .expect("parse svg");
    let mut pm = tiny_skia::Pixmap::new(size, size).unwrap();
    let k = size as f32 / tree.size().width();
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(k, k),
        &mut pm.as_mut(),
    );
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for p in pm.pixels() {
        let c = p.demultiply();
        rgba.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    ico::IconImage::from_rgba_data(size, size, rgba)
}

fn main() -> anyhow::Result<()> {
    let big = std::fs::read_to_string("docs/icons/final/rift.svg")?;
    let small = std::fs::read_to_string("docs/icons/final/rift-small.svg")?;
    let mut dir = ico::IconDir::new(ico::ResourceType::Icon);
    for s in [16u32, 24, 32, 48, 64, 256] {
        let img = render(if s <= 32 { &small } else { &big }, s);
        dir.add_entry(ico::IconDirEntry::encode(&img)?);
    }
    dir.write(std::fs::File::create("assets/rift.ico")?)?;
    Ok(())
}
