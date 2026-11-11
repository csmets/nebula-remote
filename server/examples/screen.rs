//! Renders a raw PTY capture as the screen it leaves: `screen <file> <cols> <rows>`.
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let data = std::fs::read(&args[1]).unwrap();
    let (cols, rows) = (args[2].parse().unwrap(), args[3].parse().unwrap());
    let mut parser = vt100::Parser::new(rows, cols, 0);
    parser.process(&data);
    for (i, line) in parser.screen().rows(0, cols).enumerate() {
        println!("{i:3}|{}", line.trim_end());
    }
}
