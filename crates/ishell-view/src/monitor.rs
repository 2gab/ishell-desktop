// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The monitor: what is being heard, the file it comes from, where it goes and what the
//! daemon is doing. The same panes as on Android.

use std::collections::VecDeque;

use ishell_proto::event::{Job, JobState, JobsState, LevelsFrame, MonitorFrame};
use ishell_proto::library::{BitrateMode, Track, TrackFile};

use crate::dots::Dots;
use crate::home::{Area, arrange};
use crate::pane::Pane;
use crate::text::{Line, Look, Placed, Span, span};
use crate::theme::Token;
use crate::words::join;

/// What `audio` goes back to, and how many frames of `levels` that is.
const SECONDS: usize = 30;
const BLOCKS: usize = SECONDS * 10;

/// How long the window is kept with nobody looking at it.
const GAP_MS: u64 = 3000;

/// The levels are the mean of this many frames, to be read.
const STEADY: usize = 3;

/// The width of a small graph, in cells.
const GRAPH: usize = 6;

/// The silence of the meters, in decibels.
const SILENCE: f64 = -60.0;

/// What came of the daemon while the mode was open.
#[derive(Debug, Clone, Default)]
pub struct Monitor {
    /// The highest peak of each frame, from 0 to 1000.
    peaks: VecDeque<u16>,
    /// How many frames came, in all.
    end: usize,
    recent: VecDeque<LevelsFrame>,
    /// In tenths of a percent of one core.
    cpu: VecDeque<u32>,
    last: MonitorFrame,
    left_ms: Option<u64>,
    levels_left_ms: Option<u64>,
    pub jobs: JobsState,
    /// The file of a track, by its id.
    pub file: Option<(String, TrackFile)>,
}

impl Monitor {
    pub fn levels(&mut self, frame: LevelsFrame) {
        let Some(peak) = frame.channels.iter().map(|channel| channel.peak).max() else {
            // Nothing plays: there is no level, and what was heard stays.
            self.recent.clear();
            return;
        };
        self.end += 1;
        push(&mut self.peaks, peak, BLOCKS);
        push(&mut self.recent, frame, STEADY);
    }

    pub fn frame(&mut self, frame: MonitorFrame) {
        if let Some(cpu) = frame.cpu {
            push(&mut self.cpu, cpu, GRAPH * Dots::COLUMNS);
        }
        self.last = frame;
    }

    /// Nobody looks at the levels, or at the rest, from now on.
    pub fn leave(&mut self, levels: bool, now_ms: u64) {
        *self.left_ms(levels) = Some(now_ms);
    }

    /// What is too old would be a lie about the last seconds.
    pub fn enter(&mut self, levels: bool, now_ms: u64) {
        let left = self.left_ms(levels).take();
        if left.is_none_or(|left| now_ms.saturating_sub(left) <= GAP_MS) {
            return;
        }
        if levels {
            self.peaks.clear();
            self.recent.clear();
            self.end = 0;
        } else {
            self.cpu.clear();
            self.last = MonitorFrame::default();
        }
    }

    fn left_ms(&mut self, levels: bool) -> &mut Option<u64> {
        if levels {
            &mut self.levels_left_ms
        } else {
            &mut self.left_ms
        }
    }

    /// `jobs · 1 run · 3 done`, or nothing if there are none.
    pub fn summary(&self) -> Option<String> {
        let [run, wait, done] = self.counts();
        (run + wait + done > 0).then(|| format!("jobs · {} · {done} done", active(run, wait)))
    }

    fn counts(&self) -> [usize; 3] {
        let jobs = || self.jobs.jobs.iter().chain(&self.jobs.done);
        [JobState::Run, JobState::Wait, JobState::Done]
            .map(|state| jobs().filter(|job| job.state == state).count())
    }

    /// The monitor in a few rows, for the home: `cpu`, `buf`, `jobs` and `out`. What is zero, or is
    /// not known, has no row.
    pub fn short(&self, width: usize, look: &Look) -> Vec<Line> {
        const KEY: usize = 7;
        const BLOCKS: usize = 8;
        let key = |name: &str| span(format!("{name:<KEY$}"), Token::Dim);
        let row = |name: &str, middle: Line, value: String| {
            let value = [span(value, Token::Fg)];
            let left = [vec![key(name)], middle].concat();
            let line = look.ends(&left, &value, width, 1);
            line.unwrap_or_else(|| [vec![key(name)], value.to_vec()].concat())
        };
        let output = self.last.output.as_ref();
        let cpu = self.last.cpu.filter(|cpu| *cpu > 0).map(|cpu| {
            let value = format!("{}.{}%", cpu / 10, cpu % 10);
            // Beside the number, and not beside the name.
            let room = width.saturating_sub(KEY + GRAPH + 7);
            let mut graph = vec![span(" ".repeat(room), Token::Fg)];
            graph.push(span(self.cpu_dots(look), Token::Accent));
            row("cpu", graph, value)
        });
        let buffer = output.filter(|output| output.buffer_ms > 0).map(|output| {
            let lit = lit_of(output.buffer_ms, output.target_ms, BLOCKS);
            let [on, _] = look.glyphs.blocks();
            let value = format!("{:.1}s", f64::from(output.buffer_ms) / 1000.0);
            row("buf", vec![span(on.repeat(lit), Token::Accent)], value)
        });
        let running = self.jobs.jobs.iter().filter(|job| job.kind != "autosave");
        let count = |state| running.clone().filter(|job| job.state == state).count();
        let (run, wait) = (count(JobState::Run), count(JobState::Wait));
        let text = |name: &str, text: String| {
            let room = width.saturating_sub(KEY);
            vec![key(name), span(look.fit(&text, room), Token::Fg)]
        };
        let jobs = (run + wait > 0).then(|| text("jobs", active(run, wait)));
        let out = output.and_then(|output| {
            let latency = output.latency_ms.map(|ms| format!("~{ms} ms"));
            let route = output.route.last().cloned();
            route.map(|route| text("out", join([Some(route), latency])))
        });
        [cpu, buffer, jobs, out].into_iter().flatten().collect()
    }

    /// The last measures of the processor.
    fn cpu_dots(&self, look: &Look) -> String {
        let mut dots = Dots::new(GRAPH, 1, look.glyphs);
        let heights = sparkline(self.cpu.iter().copied(), GRAPH * Dots::COLUMNS);
        for (column, height) in heights.into_iter().enumerate() {
            (0..height).for_each(|up| dots.set(column, Dots::ROWS - 1 - up));
        }
        let line = dots.line(0, |_| Token::Ok);
        line.into_iter().map(|span| span.text).collect()
    }

    /// Two columns or, with `side_by_side` false, one.
    pub fn draw(
        &self,
        title: Option<&str>,
        track: Option<&Track>,
        side_by_side: bool,
        gap: usize,
        area: Area,
        look: &Look,
    ) -> Vec<Placed> {
        let file = self.file.as_ref();
        let file = file.filter(|(id, _)| track.is_some_and(|track| track.recording_id == *id));
        let facts = Facts::of(track, file.map(|(_, file)| file));
        let title = title.unwrap_or(look.glyphs.nothing());
        let fields = |width: usize| {
            let track = track_pane(title, &facts, look);
            let half = width.saturating_sub(gap) / 2;
            let widths = if half >= SHARED && !track.lines.is_empty() {
                vec![width.saturating_sub(gap + half), half]
            } else {
                vec![width]
            };
            let output = self.output_pane(widths[widths.len() - 1], look);
            // One with nothing to say isn't there.
            let mut panes = vec![track, output];
            panes.retain(|pane| !pane.lines.is_empty());
            (panes, widths)
        };
        let below = |area: Area, taken: usize| Area {
            y: area.y + taken,
            height: area.height.saturating_sub(taken),
            ..area
        };
        let mut placed = Vec::new();
        if side_by_side {
            // As on Android, the one with the fields is wider.
            let left = Area {
                width: area.width.saturating_sub(gap) * 10 / 23,
                ..area
            };
            let right = Area {
                x: area.x + left.width + gap,
                width: area.width.saturating_sub(gap + left.width),
                ..area
            };
            let jobs = self.jobs_pane(left.width, left.height * 45 / 100, false, look);
            let room = left.height.saturating_sub(jobs.height());
            let audio = self.audio_pane(left.width, room, &facts, look);
            placed.extend(arrange(vec![audio, jobs], &[left.width], gap, left, look));
            let levels = self.levels_pane(right.width, look);
            let taken = levels.height();
            placed.extend(arrange(vec![levels], &[right.width], gap, right, look));
            let (panes, widths) = fields(right.width);
            placed.extend(arrange(panes, &widths, gap, below(right, taken), look));
        } else {
            let levels = self.levels_pane(area.width, look);
            let (panes, widths) = fields(area.width);
            let heights = panes.iter().map(Pane::height);
            let fields = if widths.len() > 1 {
                heights.max().unwrap_or_default()
            } else {
                heights.sum()
            };
            let jobs = self.jobs_pane(area.width, area.height, true, look);
            let others = levels.height() + fields + jobs.height();
            let room = area.height.saturating_sub(others);
            let audio = self.audio_pane(area.width, room, &facts, look);
            let mut taken = audio.height() + levels.height();
            placed.extend(arrange(vec![audio, levels], &[area.width], gap, area, look));
            placed.extend(arrange(panes, &widths, gap, below(area, taken), look));
            taken += fields;
            placed.extend(arrange(
                vec![jobs],
                &[area.width],
                gap,
                below(area, taken),
                look,
            ));
        }
        placed
    }

    /// The last seconds mirrored around the middle, the newest at the right. The color changes
    /// away from the middle.
    fn audio_pane(&self, width: usize, room: usize, facts: &Facts, look: &Look) -> Pane {
        const MOST_ROWS: usize = 12;
        let inside = width.saturating_sub(4);
        // The borders and the axis. The middle is between two rows.
        let half = (room.saturating_sub(3).min(MOST_ROWS) / 2).max(1);
        let mut dots = Dots::new(inside, half * 2, look.glyphs);
        let (columns, rows) = dots.size();
        let heights = waveform(&self.peaks, self.end, columns, rows / 2);
        for (column, height) in heights.iter().enumerate() {
            for up in 0..*height {
                dots.set(column, rows / 2 - 1 - up);
                dots.set(column, rows / 2 + up);
            }
            if *height == 0 && column % Dots::COLUMNS == 0 {
                dots.set(column, rows / 2 - 1);
            }
        }
        let line = |row: usize| {
            let from_middle = if row < half {
                half - 1 - row
            } else {
                row - half
            };
            let color = match (from_middle * 2 + 1) * 100 / (half * 2) {
                ..25 => Token::Deep,
                25..50 => Token::Accent2,
                50..70 => Token::Accent,
                _ => Token::Ok,
            };
            dots.line(row, |cell| {
                let mut columns = heights[cell * Dots::COLUMNS..].iter().take(Dots::COLUMNS);
                if columns.any(|height| *height > 0) {
                    color
                } else {
                    Token::Faint
                }
            })
        };
        let mut lines: Vec<_> = (0..half * 2).map(line).collect();
        let minus = look.glyphs.minus();
        let [start, middle] = [SECONDS, SECONDS / 2].map(|seconds| format!("{minus}{seconds}s"));
        let before = (inside.saturating_sub(middle.chars().count()) / 2)
            .saturating_sub(start.chars().count());
        let axis = vec![span(
            format!("{start}{}{middle}", " ".repeat(before)),
            Token::Faint,
        )];
        let axis = look.ends(&axis, &[span("now", Token::Faint)], inside, 1);
        lines.push(axis.unwrap_or_default());
        Pane {
            label: format!("audio · {SECONDS}s"),
            corner: facts.format.join(" · "),
            lines,
            ..Pane::default()
        }
    }

    fn levels_pane(&self, width: usize, look: &Look) -> Pane {
        let minus = look.glyphs.minus();
        let decibels = |amplitude: Option<f64>| {
            amplitude.map_or(look.glyphs.nothing().to_owned(), |amplitude| {
                let text = format!("{:.1}", decibels_of(amplitude).abs());
                let sign = if text == "0.0" { "" } else { minus };
                format!("{sign}{text}")
            })
        };
        let channels = self.recent.iter().flat_map(|frame| &frame.channels);
        let peak = channels.map(|channel| channel.peak).max();
        let peak = peak.map(|peak| f64::from(peak) / 1000.0);
        let [left, right] = [0, 1].map(|side| self.rms(side));
        let both = left.zip(right);
        let both = both.map(|(left, right)| f64::midpoint(left * left, right * right).sqrt());
        let peak = format!("peak {}", decibels(peak));
        let mut corner = format!("rms {} dB · {peak}", decibels(both));
        if (look.measure)(&corner) + "levels".len() + 9 > width {
            corner = peak;
        }
        let cells = width.saturating_sub(4 + 2 + 5);
        let row = |(side, amplitude): (&str, Option<f64>)| {
            let level = amplitude.map(|amplitude| 1.0 - decibels_of(amplitude) / SILENCE);
            let lit = (level.unwrap_or(0.0) * cells as f64).round() as usize;
            let percent = level.map_or(look.glyphs.nothing().to_owned(), |level| {
                format!("{:.0}%", level * 100.0)
            });
            let mut line = vec![key(side, 2)];
            // By where the block ends.
            line.extend(blocks(lit, cells, look, |at| match (at + 1) * 100 {
                end if end <= cells * 60 => Token::Ok,
                end if end <= cells * 85 => Token::Warn,
                _ => Token::Err,
            }));
            line.push(span(format!("{percent:>5}"), Token::Fg));
            line
        };
        Pane {
            label: "levels".to_owned(),
            corner,
            lines: [("L", left), ("R", right)].map(row).into(),
            ..Pane::default()
        }
    }

    /// The amplitude of a channel, from 0 to 1. With only one, it is on both sides.
    fn rms(&self, side: usize) -> Option<f64> {
        let channels = self.recent.iter().filter_map(|frame| {
            let channel = frame.channels.get(side).or(frame.channels.first());
            channel.map(|channel| f64::from(channel.rms) / 1000.0)
        });
        let squares: Vec<_> = channels.map(|rms| rms * rms).collect();
        let count = squares.len() as f64;
        (!squares.is_empty()).then(|| (squares.iter().sum::<f64>() / count).sqrt())
    }

    /// Only what is known.
    fn output_pane(&self, width: usize, look: &Look) -> Pane {
        const KEY: usize = 8;
        const BLOCKS: usize = 8;
        let inside = width.saturating_sub(4);
        let output = self.last.output.as_ref();
        let field = |name: &str, value: String| vec![key(name, KEY), span(value, Token::Fg)];
        // The graph gives way to the number.
        let graph = |name: &str, graph: Line, value: String| {
            let mut left = vec![key(name, KEY)];
            left.extend(graph);
            let right = [span(&value, Token::Fg)];
            let line = look.ends(&left, &right, inside, 1);
            line.unwrap_or_else(|| field(name, value.clone()))
        };
        let latency = output.and_then(|output| output.latency_ms);
        let buffer = output.map(|output| {
            let lit = lit_of(output.buffer_ms, output.target_ms, BLOCKS);
            (lit, format!("{:.1}s", f64::from(output.buffer_ms) / 1000.0))
        });
        let buffer = buffer.map(|(lit, value)| {
            let graph_of = blocks(lit, BLOCKS, look, |_| Token::Accent);
            graph("buffer", graph_of, value)
        });
        let cpu = self.last.cpu;
        let cpu = cpu.map(|cpu| format!("{}.{}%", cpu / 10, cpu % 10));
        let dots = self.cpu_dots(look);
        let route = output.map_or(&[][..], |output| &output.route);
        Pane {
            label: "output".to_owned(),
            lines: [
                route_line(route, inside, look),
                latency.map(|ms| field("latency", format!("~{ms} ms"))),
                buffer,
                cpu.map(|cpu| graph("cpu", vec![span(&dots, Token::Ok)], cpu)),
            ]
            .into_iter()
            .flatten()
            .collect(),
            ..Pane::default()
        }
    }

    /// The ones that run, then the ones that wait and the last that ended. `most` rows, borders
    /// included, and with `totals` one more line.
    fn jobs_pane(&self, width: usize, most: usize, totals: bool, look: &Look) -> Pane {
        const SHORTEST_NAME: usize = 10;
        let inside = width.saturating_sub(4);
        let fixed = 3 + 1 + 1 + 5 + 5;
        let has_bar = inside >= fixed + GRAPH + 1 + SHORTEST_NAME;
        let name = inside.saturating_sub(fixed + if has_bar { GRAPH + 1 } else { 0 });
        let row = |id: Span, job: Span, state: Span, bar: Option<Line>, percent: Span| {
            let spaces = |count: usize| span(" ".repeat(count), Token::Fg);
            let room = name.saturating_sub((look.measure)(&job.text));
            let mut line = vec![id, spaces(1), job, spaces(room + 1), state];
            if has_bar {
                line.push(spaces(1));
                line.extend(bar.unwrap_or_else(|| vec![spaces(GRAPH)]));
            }
            line.push(percent);
            line
        };
        let faint = |text: &str| span(text, Token::Faint);
        let mut lines = vec![row(
            faint(" id"),
            faint(&look.fit("job", name)),
            faint("state"),
            None,
            faint("    %"),
        )];
        let of = |state: JobState| self.jobs.jobs.iter().filter(move |job| job.state == state);
        let jobs = of(JobState::Run).chain(of(JobState::Wait));
        let rows = jobs.chain(&self.jobs.done).map(|job: &Job| {
            let (state, color) = match job.state {
                JobState::Run => ("run  ", Token::Ok),
                JobState::Wait => ("wait ", Token::Warn),
                JobState::Done => ("done ", Token::Dim),
            };
            let is_done = job.state == JobState::Done;
            let text = if is_done { Token::Dim } else { Token::Fg };
            let bar = if job.state == JobState::Wait {
                vec![span(look.glyphs.star().repeat(GRAPH), Token::Faint)]
            } else {
                let lit = progress(job.percent);
                let full = |count: usize| look.glyphs.dots(u8::MAX).repeat(count);
                let color = if is_done { Token::Deep } else { Token::Ok };
                vec![
                    span(full(lit), color),
                    span(full(GRAPH - lit), Token::Surface),
                ]
            };
            let percent = job.percent.map(|percent| percent.to_string());
            let percent = percent.unwrap_or_else(|| look.glyphs.nothing().to_owned());
            row(
                span(format!("{:>3}", job.number), Token::Dim),
                span(look.fit(&job.kind, name), text),
                span(state, color),
                Some(bar),
                span(format!("{percent:>5}"), text),
            )
        });
        lines.extend(rows);
        lines.truncate(most.saturating_sub(2 + usize::from(totals)).max(1));
        if totals {
            let [run, wait, done] = self.counts();
            let active = span(format!("{} · ", active(run, wait)), Token::Dim);
            let total = span((run + wait + done).to_string(), Token::Fg);
            lines.extend(look.ends(&[], &[active, total], inside, 0));
        }
        let killable = self.jobs.jobs.iter().any(|job| job.killable);
        Pane {
            label: "jobs".to_owned(),
            corner: if killable { ":kill <n>" } else { "" }.to_owned(),
            focused: true,
            lines,
            ..Pane::default()
        }
    }
}

/// `track` and `output` are only side by side with this much for each: `acoustid` and
/// `44.1k 16b st`, and the borders.
const SHARED: usize = 9 + 12 + 4;

fn push<T>(list: &mut VecDeque<T>, item: T, most: usize) {
    if list.len() == most {
        list.pop_front();
    }
    list.push_back(item);
}

/// How many blocks of `blocks` stand for what is ready of what there should be.
fn lit_of(now_ms: u32, target_ms: u32, blocks: usize) -> usize {
    let (now, most) = (now_ms as usize, target_ms.max(1) as usize);
    let lit = (now * blocks * 2 + most) / (most * 2);
    lit.clamp(usize::from(now > 0), blocks)
}

/// `1 run · 1 wait`: the second only when something waits.
fn active(run: usize, wait: usize) -> String {
    let wait = (wait > 0).then(|| format!("{wait} wait"));
    join([Some(format!("{run} run")), wait])
}

fn key(name: &str, width: usize) -> Span {
    span(format!("{name:<width$}"), Token::Accent).bold()
}

/// `cells` blocks, the first `lit` in the color of their place.
fn blocks(lit: usize, cells: usize, look: &Look, color: impl Fn(usize) -> Token) -> Line {
    let [on, off] = look.glyphs.blocks();
    crate::viz::merge((0..cells).map(|at| {
        if at < lit {
            (on, color(at), None)
        } else {
            (off, Token::Surface, None)
        }
    }))
}

/// `ishelld → alsa → pipewire`. The last one is what changes: the first ones give way.
fn route_line(route: &[String], width: usize, look: &Look) -> Option<Line> {
    let last = route.last()?;
    let lines = (0..route.len()).map(|from| {
        let mut line = Line::new();
        for step in &route[from..route.len() - 1] {
            line.push(span(step, Token::Fg));
            line.push(span(format!(" {} ", look.glyphs.then()), Token::Faint));
        }
        line.push(span(last, Token::Accent));
        line
    });
    let mut lines = lines.filter(|line| look.width(line) <= width);
    let cut = || vec![span(look.fit(last, width), Token::Accent)];
    Some(lines.next().unwrap_or_else(cut))
}

/// What is known of the current track and of its file.
#[derive(Debug, Default)]
struct Facts {
    codec: Option<String>,
    rate: Option<String>,
    /// `44.1k`, `16b`, `st`.
    format: Vec<String>,
    size: Option<String>,
    mbid: bool,
    acoustid: bool,
}

impl Facts {
    fn of(track: Option<&Track>, file: Option<&TrackFile>) -> Self {
        let Some(track) = track else {
            return Self::default();
        };
        let mode = file.and_then(|file| file.bitrate_mode);
        let mode = mode.map_or("", |mode| match mode {
            BitrateMode::Cbr => " cbr",
            BitrateMode::Vbr => " vbr",
        });
        let bytes = file.map(|file| file.size).filter(|size| *size > 0);
        let declared = track.bitrate.filter(|rate| *rate > 0);
        // The mean of the file, when it doesn't say.
        let mean = || {
            let length = track.duration_ms.filter(|ms| *ms > 0)?;
            let rate = bytes? as f64 * 8.0 / length as f64;
            Some(format!("~{rate:.0}k"))
        };
        let channels = file.and_then(|file| file.channels);
        let format = [
            track.sample_rate.filter(|rate| *rate > 0).map(kilohertz),
            file.and_then(|file| file.bits)
                .map(|bits| format!("{bits}b")),
            channels.map(|count| match count {
                1 => "mono".to_owned(),
                2 => "st".to_owned(),
                count => format!("{count}ch"),
            }),
        ];
        Self {
            codec: track.codec.as_ref().map(|codec| format!("{codec}{mode}")),
            rate: declared.map(|rate| format!("{rate}k")).or_else(mean),
            format: format.into_iter().flatten().collect(),
            size: bytes.map(size),
            mbid: file.is_some_and(|file| file.mbid.is_some()),
            acoustid: file.is_some_and(|file| file.acoustid.is_some()),
        }
    }
}

/// Only what is known: a file without an id has no line for it.
fn track_pane(title: &str, facts: &Facts, look: &Look) -> Pane {
    let field = |name: &str, value: &str, color| vec![key(name, 9), span(value, color)];
    let text = |name: &str, value: Option<&str>| Some(field(name, value?, Token::Fg));
    let tag =
        |name: &str, is_there: bool| is_there.then(|| field(name, look.glyphs.tagged(), Token::Ok));
    let format = facts.format.join(" ");
    Pane {
        label: format!("track · {title}"),
        lines: [
            text("codec", facts.codec.as_deref()),
            text("rate", facts.rate.as_deref()),
            text("fmt", Some(format.as_str()).filter(|text| !text.is_empty())),
            text("size", facts.size.as_deref()),
            tag("mbid", facts.mbid),
            tag("acoustid", facts.acoustid),
        ]
        .into_iter()
        .flatten()
        .collect(),
        ..Pane::default()
    }
}

/// `44.1k`, `48k`, `22.05k`
fn kilohertz(hertz: u32) -> String {
    format!("{}k", f64::from(hertz) / 1000.0)
}

/// `12.3 MB`, of a million bytes each.
fn size(bytes: u64) -> String {
    if bytes < 1_000_000 {
        format!("{:.0} kB", (bytes as f64 / 1000.0).max(1.0))
    } else {
        format!("{:.1} MB", bytes as f64 / 1_000_000.0)
    }
}

/// Of an amplitude from 0 to 1, and never below the silence.
fn decibels_of(amplitude: f64) -> f64 {
    (20.0 * amplitude.log10()).clamp(SILENCE, 0.0)
}

/// How many dots each column has on each side of the middle: the highest peak in it, and at
/// least one. Zero where nothing was heard yet.
///
/// The columns are cut at fixed places of everything that was heard, and not of the window: a
/// peak has the same height all the way to the left.
fn waveform(peaks: &VecDeque<u16>, end: usize, columns: usize, half: usize) -> Vec<usize> {
    let (wide, end) = (columns as i64, end as i64);
    let blocks = BLOCKS as i64;
    let first = end - peaks.len() as i64;
    let newest = (end * wide + blocks - 1) / blocks - 1;
    let height = |index: i64| {
        let column = newest - (wide - 1) + index;
        let from = (column * blocks).div_euclid(wide);
        let to = ((column + 1) * blocks).div_euclid(wide).max(from + 1);
        let heard =
            (from.max(first)..to.min(end)).filter_map(|at| peaks.get((at - first) as usize));
        heard.max().map_or(0, |peak| {
            ((usize::from(*peak) * half + 500) / 1000).clamp(1, half.max(1))
        })
    };
    (0..wide).map(height).collect()
}

/// How many dots each column has, the newest at the right. The top is the first of a few round
/// numbers that holds them all: what is steady doesn't look full.
fn sparkline(tenths: impl DoubleEndedIterator<Item = u32>, columns: usize) -> Vec<usize> {
    let mut shown: Vec<_> = tenths.rev().take(columns).collect();
    shown.reverse();
    let highest = shown.iter().max().copied().unwrap_or(0);
    let ceilings = [100, 250, 500, 1000];
    let top = ceilings.into_iter().find(|top| highest <= *top);
    let top = top.unwrap_or(1000) as usize;
    let height = |value: u32| ((value as usize * Dots::ROWS * 2 + top) / (top * 2)).clamp(1, 4);
    let mut heights = vec![0; columns - shown.len()];
    heights.extend(shown.into_iter().map(height));
    heights
}

/// How many cells of a bar are lit: any progress lights one, and only 100% all of them.
fn progress(percent: Option<u8>) -> usize {
    match percent {
        None | Some(0) => 0,
        Some(100..) => GRAPH,
        Some(percent) => ((usize::from(percent) * GRAPH + 50) / 100).clamp(1, GRAPH - 1),
    }
}

#[cfg(test)]
mod tests {
    use ishell_proto::event::ChannelLevel;

    use super::*;
    use crate::text::tests::{LOOK, plain};

    fn wave(peaks: &[u16], end: usize, columns: usize, half: usize) -> Vec<usize> {
        waveform(&peaks.iter().copied().collect(), end, columns, half)
    }

    /// The same cases as on Android.
    #[test]
    fn the_wave_has_a_column_for_each_piece_of_the_window() {
        let heights = wave(&[0, 500, 1000], 3, 300, 20);
        assert_eq!(heights[..297], [0; 297]);
        assert_eq!(heights[297..], [1, 10, 20]);
        assert_eq!(wave(&[], 0, 4, 8), [0; 4]);
        for columns in [7, 88, 150, 300, 420] {
            assert!(wave(&[500; 300], 1234, columns, 8).iter().all(|h| *h == 4));
        }
        let mut peaks = [100; 300];
        peaks[4] = 800;
        let expected = [vec![8], vec![1; 29]].concat();
        assert_eq!(wave(&peaks, 300, 30, 10), expected);
    }

    #[test]
    fn a_peak_keeps_its_column_while_it_moves() {
        let mut monitor = Monitor::default();
        let mut place = 88;
        for at in 0..290 {
            let peak = if at == 0 { 1000 } else { 100 };
            let channels = vec![ChannelLevel { rms: 0, peak }];
            monitor.levels(LevelsFrame { channels });
            let heights = waveform(&monitor.peaks, monitor.end, 88, 10);
            let loud: Vec<_> = (0..88).filter(|at| heights[*at] == 10).collect();
            assert_eq!(loud.len(), 1, "{at}");
            assert!(loud[0] <= place && place - loud[0] <= 1, "{at}");
            place = loud[0];
        }
    }

    #[test]
    fn the_graphs_have_the_heights_of_android() {
        let spark = |values: &[u32], columns| sparkline(values.iter().copied(), columns);
        assert_eq!(spark(&[0, 4, 70], 5), [0, 0, 1, 1, 3]);
        assert_eq!(spark(&[150; 3], 3), [2, 2, 2]);
        assert_eq!(spark(&[1300], 1), [4]);
        assert_eq!(spark(&[1, 2, 100], 1), [4]);
        let percents = [None, Some(0), Some(1), Some(64), Some(99), Some(100)];
        assert_eq!(percents.map(progress), [0, 0, 1, 4, 5, 6]);
    }

    #[test]
    fn the_meter_has_three_zones_and_is_in_decibels() {
        let mut monitor = Monitor::default();
        let level = |rms| ChannelLevel { rms, peak: 1000 };
        for _ in 0..5 {
            let channels = vec![level(1000), level(0)];
            monitor.levels(LevelsFrame { channels });
        }
        let pane = monitor.levels_pane(31, &LOOK);
        assert_eq!(pane.corner, "peak 0.0");
        let [left, right] = &pane.lines[..] else {
            panic!("{pane:?}");
        };
        let zone = |token| {
            let mut spans = left.iter().filter(|span| span.fg == token);
            spans.next().map_or(0, |span| span.text.chars().count())
        };
        assert_eq!([Token::Ok, Token::Warn, Token::Err].map(zone), [12, 5, 3]);
        assert!(plain(left).ends_with(" 100%") && plain(right).ends_with("   0%"));
        assert_eq!(
            monitor.levels_pane(60, &LOOK).corner,
            "rms −3.0 dB · peak 0.0"
        );
        // Paused, there is no level, and the wave stays.
        monitor.levels(LevelsFrame::default());
        let pane = monitor.levels_pane(60, &LOOK);
        assert_eq!(pane.corner, "rms — dB · peak —");
        assert_eq!(monitor.peaks.len(), 5);
        // Only one channel is on both sides.
        let channels = vec![level(500)];
        monitor.levels(LevelsFrame { channels });
        assert_eq!(monitor.rms(0), monitor.rms(1));
    }

    #[test]
    fn what_is_too_old_goes_away() {
        let mut monitor = Monitor::default();
        let channels = vec![ChannelLevel { rms: 1, peak: 2 }];
        monitor.levels(LevelsFrame { channels });
        monitor.leave(true, 10_000);
        monitor.leave(false, 10_000);
        monitor.enter(true, 12_000);
        monitor.enter(false, 12_000);
        assert_eq!(monitor.peaks.len(), 1);
        monitor.leave(true, 20_000);
        monitor.leave(false, 20_000);
        monitor.enter(true, 24_000);
        monitor.enter(false, 24_000);
        assert!(monitor.peaks.is_empty() && monitor.recent.is_empty());
    }

    #[test]
    fn the_route_keeps_its_end() {
        let route = ["ishelld", "alsa", "pipewire"].map(str::to_owned);
        let line = |width| plain(&route_line(&route, width, &LOOK).unwrap());
        assert_eq!(line(40), "ishelld → alsa → pipewire");
        assert_eq!(line(20), "alsa → pipewire");
        assert_eq!(line(6), "pipew…");
        assert_eq!(route_line(&[], 20, &LOOK), None);
    }

    #[test]
    fn the_file_is_said_as_on_android() {
        assert_eq!(
            [44_100, 48_000, 22_050].map(kilohertz),
            ["44.1k", "48k", "22.05k"]
        );
        assert_eq!(
            [12_345_678, 42_000, 3].map(size),
            ["12.3 MB", "42 kB", "1 kB"]
        );
        let track = Track {
            codec: Some("opus".to_owned()),
            duration_ms: Some(10_000),
            sample_rate: Some(48_000),
            ..Track::default()
        };
        let file = TrackFile {
            size: 320_000,
            channels: Some(6),
            ..TrackFile::default()
        };
        let facts = Facts::of(Some(&track), Some(&file));
        assert_eq!(facts.rate.as_deref(), Some("~256k"));
        assert_eq!(facts.format, ["48k", "6ch"]);
    }

    #[test]
    fn what_is_not_known_has_no_line() {
        let track = Track {
            codec: Some("flac".to_owned()),
            ..Track::default()
        };
        let mut file = TrackFile::default();
        let lines = |file: &TrackFile| {
            let pane = track_pane("—", &Facts::of(Some(&track), Some(file)), &LOOK);
            pane.lines
                .iter()
                .map(|line| plain(line))
                .collect::<Vec<_>>()
        };
        assert_eq!(lines(&file), ["codec    flac"]);
        file.mbid = Some("id".to_owned());
        assert_eq!(lines(&file), ["codec    flac", "mbid     ✓ tag"]);

        let mut monitor = Monitor::default();
        assert!(monitor.output_pane(40, &LOOK).lines.is_empty());
        monitor.last.cpu = Some(12);
        assert_eq!(monitor.output_pane(40, &LOOK).lines.len(), 1);
        // And a pane without lines isn't there.
        let area = Area {
            x: 0,
            y: 0,
            width: 60,
            height: 40,
        };
        let placed = monitor.draw(None, None, false, 1, area, &LOOK);
        let text: String = placed.iter().map(|placed| plain(&placed.line)).collect();
        assert!(!text.contains("track") && text.contains("output"), "{text}");
    }
}
