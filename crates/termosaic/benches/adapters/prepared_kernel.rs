//! Prepared Termosaic 0.3 human-document benchmark adapter.

use std::io::{self, Write};
use std::num::NonZeroU16;
use std::sync::{Arc, Mutex};

use termosaic::{
    ColorChoice, ColorDepth, Console, ConsoleOptions, DestinationOptions, Doc, HumanLayoutOptions,
    HumanRenderCapacity, HumanWriter, OutputClass, PreparedDoc, Stream, TerminalCapabilities,
    themes, tokens,
};

use crate::harness_v1::{BenchmarkAdapter, RunResult, Workload};

pub struct PreparedAdapter;

#[derive(Clone, Default)]
struct DigestSink(Arc<Mutex<DigestState>>);

#[derive(Default)]
struct DigestState {
    hash: u64,
    bytes: u64,
}

impl DigestSink {
    fn reset(&self) {
        let mut state = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.hash = 0xcbf29ce484222325;
        state.bytes = 0;
    }

    fn fingerprint(&self) -> u64 {
        let state = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.hash ^ state.bytes.rotate_left(17)
    }
}

impl Write for DigestSink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut state = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for byte in bytes {
            state.hash = (state.hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3);
        }
        state.bytes = state.bytes.saturating_add(bytes.len() as u64);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub struct PreparedCase {
    writer: HumanWriter,
    doc: PreparedDoc,
    sink: DigestSink,
    capacity: HumanRenderCapacity,
}

impl BenchmarkAdapter for PreparedAdapter {
    type Prepared = PreparedCase;

    fn implementation(&self) -> &'static str {
        "prepared-kernel"
    }

    fn prepare(&self, workload: Workload) -> Result<Self::Prepared, String> {
        let sink = DigestSink::default();
        let destination = DestinationOptions {
            output_class: OutputClass::Human,
            color: if workload.color {
                ColorChoice::Always
            } else {
                ColorChoice::Never
            },
            terminal: TerminalCapabilities {
                is_terminal: true,
                color_depth: ColorDepth::TrueColor,
                width: NonZeroU16::new(workload.width),
                interactive_cursor: true,
            },
        };
        let console = Console::with_writers(
            sink.clone(),
            io::sink(),
            ConsoleOptions {
                stdout: destination,
                stderr: destination,
                theme: themes::default(),
            },
        )
        .map_err(|error| error.to_string())?;
        let mut writer = console
            .human(Stream::Stdout)
            .map_err(|error| error.to_string())?;
        let source = representative_doc();
        let doc = source.prepare().map_err(|error| error.to_string())?;
        drop(source);
        let capacity = writer
            .warm_rendering(&doc, HumanLayoutOptions::fast())
            .map_err(|error| error.to_string())?;
        Ok(PreparedCase {
            writer,
            doc,
            sink,
            capacity,
        })
    }

    fn run(&self, prepared: &mut Self::Prepared) -> Result<RunResult, String> {
        prepared.sink.reset();
        prepared
            .writer
            .doc_strict(&prepared.doc, HumanLayoutOptions::fast())
            .map_err(|error| error.to_string())?;
        Ok(RunResult {
            fingerprint: prepared.sink.fingerprint(),
        })
    }

    fn retained_capacity(&self, prepared: &Self::Prepared) -> u64 {
        let capacity = prepared.capacity;
        [
            capacity.fast.work_items,
            capacity.exact.memo_entries,
            capacity.exact.retained_candidates,
            capacity.exact.frontier_scratch,
            capacity.exact.work_items,
            capacity.plan_nodes,
            capacity.visit.work_items,
            capacity.visit.annotation_depth,
            capacity.ansi_bytes,
        ]
        .into_iter()
        .map(|value| u64::try_from(value).unwrap_or(u64::MAX))
        .fold(0, u64::saturating_add)
    }
}

fn representative_doc() -> Doc {
    Doc::concat([
        Doc::token(tokens::TEXT_HEADING, Doc::text("Prepared layout kernel")),
        Doc::hard_line(),
        Doc::group(Doc::concat([
            Doc::token(tokens::TEXT_LABEL, Doc::text("status:")),
            Doc::line(),
            Doc::token(tokens::STATUS_SUCCESS, Doc::text("ready")),
            Doc::line(),
            Doc::text("with Unicode 界 and nested output"),
        ])),
        Doc::hard_line(),
        Doc::fill([
            Doc::text("alpha"),
            Doc::line(),
            Doc::text("beta"),
            Doc::line(),
            Doc::text("gamma"),
            Doc::line(),
            Doc::text("delta"),
        ]),
    ])
}
