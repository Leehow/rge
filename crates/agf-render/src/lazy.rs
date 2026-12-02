//! Pipelines created on first use (docs/09 start-up): GI bake pipelines cost ~10 s of DX12
//! shader compilation per process and most worlds never enable GI. The pipeline is identical to
//! an eagerly created one; only the moment of creation moves.
use std::sync::OnceLock;
use wgpu as w;

pub(crate) struct LazyPipeline<T = w::RenderPipeline> {
    name: &'static str,
    cell: OnceLock<T>,
    make: Box<dyn Fn() -> T + Send + Sync>,
}

impl<T> LazyPipeline<T> {
    pub(crate) fn new(name: &'static str, make: impl Fn() -> T + Send + Sync + 'static) -> Self {
        Self { name, cell: OnceLock::new(), make: Box::new(make) }
    }

    pub(crate) fn get(&self) -> &T {
        self.cell.get_or_init(|| agf_core::timing::timed(self.name, &self.make))
    }
}
