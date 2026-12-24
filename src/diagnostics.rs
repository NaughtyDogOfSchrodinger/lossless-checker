// The optional diagnostics implementation lands separately from the streaming engine.
use serde::Serialize;

#[derive(Serialize)]
pub struct DiagnosticReport;

pub struct Diagnostics;

impl Diagnostics {
    pub fn new(_sample_rate: u32, _channels: usize) -> Self {
        Self
    }

    pub fn observe(&mut self, _channel: usize, _power: &[f64]) {}
    pub fn finish(self) -> DiagnosticReport {
        DiagnosticReport
    }
}
