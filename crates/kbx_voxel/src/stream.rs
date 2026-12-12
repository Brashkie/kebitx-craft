//! Asynchronous chunk streaming: dedicated background threads load, generate,
//! mesh and save columns while the main thread keeps rendering. The main
//! thread only submits jobs and collects finished results, so world work
//! never stalls a frame.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

use crate::block::Block;
use crate::chunk::Column;
use crate::mesh::{ColumnMesh, mesh_buffer};
use crate::persist;
use crate::worldgen::WorldGen;

pub enum Job {
    /// Load the column from disk if it was saved, otherwise generate it.
    Generate { x: i32, z: i32 },
    /// `blocks` is a 3x3-column region buffer (see `light::copy_columns`).
    Mesh {
        x: i32,
        z: i32,
        version: u32,
        lod: u8,
        blocks: Box<[Block]>,
    },
    /// Compress and write a modified column that is being unloaded.
    Save {
        x: i32,
        z: i32,
        blocks: Box<[Block]>,
    },
}

pub enum Done {
    /// `loaded`: read from disk rather than generated.
    Generated {
        col: Column,
        loaded: bool,
    },
    /// The region buffer comes back so it can be reused.
    Meshed {
        x: i32,
        z: i32,
        version: u32,
        mesh: ColumnMesh,
        blocks: Box<[Block]>,
    },
    Saved {
        x: i32,
        z: i32,
    },
}

struct Queue {
    state: Mutex<(VecDeque<Job>, bool)>, // (jobs, shutdown)
    ready: Condvar,
}

pub struct Streamer {
    queue: Arc<Queue>,
    results: Receiver<Done>,
    workers: Vec<JoinHandle<()>>,
    in_flight: usize,
}

struct Context {
    generator: Arc<WorldGen>,
    save_dir: Option<PathBuf>,
}

impl Streamer {
    pub fn new(workers: usize, generator: Arc<WorldGen>, save_dir: Option<PathBuf>) -> Streamer {
        let queue = Arc::new(Queue {
            state: Mutex::new((VecDeque::new(), false)),
            ready: Condvar::new(),
        });
        let ctx = Arc::new(Context {
            generator,
            save_dir,
        });
        let (tx, results) = channel();
        let workers = (0..workers.max(1))
            .map(|i| {
                let (q, tx, ctx) = (Arc::clone(&queue), tx.clone(), Arc::clone(&ctx));
                thread::Builder::new()
                    .name(format!("kbx-stream-{i}"))
                    .spawn(move || worker(&q, &tx, &ctx))
                    .expect("failed to spawn streaming thread")
            })
            .collect();
        Streamer {
            queue,
            results,
            workers,
            in_flight: 0,
        }
    }

    pub fn workers(&self) -> usize {
        self.workers.len()
    }

    /// Jobs submitted and not yet collected.
    pub fn in_flight(&self) -> usize {
        self.in_flight
    }

    /// Queues a job; `urgent` jobs jump the queue (e.g. remesh after an edit).
    pub fn submit(&mut self, job: Job, urgent: bool) {
        let mut s = self.queue.state.lock().unwrap();
        if urgent {
            s.0.push_front(job);
        } else {
            s.0.push_back(job);
        }
        drop(s);
        self.in_flight += 1;
        self.queue.ready.notify_one();
    }

    /// Finished results, without blocking.
    pub fn poll(&mut self) -> Vec<Done> {
        let done: Vec<Done> = self.results.try_iter().collect();
        self.in_flight -= done.len();
        done
    }
}

fn worker(queue: &Queue, tx: &Sender<Done>, ctx: &Context) {
    loop {
        let job = {
            let mut s = queue.state.lock().unwrap();
            loop {
                if s.1 {
                    // Shutting down: finish pending saves, drop everything else.
                    match s.0.pop_front() {
                        Some(job @ Job::Save { .. }) => break job,
                        Some(_) => continue,
                        None => return,
                    }
                }
                if let Some(job) = s.0.pop_front() {
                    break job;
                }
                s = queue.ready.wait(s).unwrap();
            }
        };
        let done = match job {
            Job::Generate { x, z } => {
                let loaded =
                    ctx.save_dir
                        .as_deref()
                        .and_then(|dir| match persist::load_column(dir, x, z) {
                            Ok(col) => col,
                            Err(e) => {
                                eprintln!("warning: {e}; regenerating column {x},{z}");
                                None
                            }
                        });
                match loaded {
                    Some(col) => Done::Generated { col, loaded: true },
                    None => Done::Generated {
                        col: ctx.generator.generate(x, z),
                        loaded: false,
                    },
                }
            }
            Job::Mesh {
                x,
                z,
                version,
                lod,
                mut blocks,
            } => {
                let mesh = mesh_buffer(&mut blocks, x, z, lod);
                Done::Meshed {
                    x,
                    z,
                    version,
                    mesh,
                    blocks,
                }
            }
            Job::Save { x, z, blocks } => {
                if let Some(dir) = ctx.save_dir.as_deref() {
                    if let Err(e) = persist::save_column(dir, x, z, &blocks) {
                        eprintln!("error: cannot save column {x},{z}: {e}");
                    }
                }
                Done::Saved { x, z }
            }
        };
        // The receiver may already be gone during shutdown; that is fine.
        let _ = tx.send(done);
    }
}

impl Drop for Streamer {
    fn drop(&mut self) {
        self.queue.state.lock().unwrap().1 = true;
        self.queue.ready.notify_all();
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
    }
}
