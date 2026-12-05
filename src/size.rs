use takumi_terminal_browser::response::Reply;
pub type Pair = (u32, u32);
#[derive(Default)]
pub struct Sizes {
    pub area: Option<Pair>,
    pub cell: Option<Pair>,
    pub grid: Option<Pair>,
}
impl Sizes {
    pub fn record(&mut self, r: &Reply) {
        match *r {
            Reply::AreaPixels(w, h) => self.area = Some((w, h)),
            Reply::CellPixels(w, h) => self.cell = Some((w, h)),
            Reply::Cells(w, h) => self.grid = Some((w, h)),
            _ => (),
        }
    }
    pub fn complete(&self) -> bool {
        self.area.is_some() && self.cell.is_some() && self.grid.is_some()
    }
}

pub fn report(label: &str, measured: Option<Pair>, configured: Option<Pair>) {
    match (measured, configured) {
        (Some((w, h)), _) => eprintln!("{label}: {w}x{h} (reported; not a renderer measurement)"),
        (None, Some((w, h))) => eprintln!("{label}: {w}x{h} (configured fallback; no report)"),
        _ => eprintln!("{label}: unknown (no report)"),
    }
}
