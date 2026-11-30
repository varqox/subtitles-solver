use std::{
    cmp::{max, min},
    path::Path,
};

use log::{LevelFilter, debug, info, warn};

use crate::ffprobe::StreamInfo;

mod decoders;
mod encoders;
mod ffprobe;
mod solver;
mod voice_activity_detector;

#[derive(Debug)]
struct Subtitles(Vec<Subtitle>);

impl Subtitles {
    fn sorted(mut self) -> Self {
        self.0.sort_by(|a, b| a.beg.total_cmp(&b.beg));
        self
    }
}

#[derive(Debug)]
struct Subtitle {
    beg: f64,
    end: f64,
    text: String,
}

pub mod cli {
    use std::path::PathBuf;

    use clap::{Parser, Subcommand};

    #[derive(Parser, Debug)]
    #[command(
        name = "subtitles-solver",
        version,
        about = "Synchronize subtitles to match times of another subtitles with math and algorithms"
    )]
    pub struct Args {
        /// Print debug logs
        #[arg(short, long)]
        pub debug: bool,
        #[command(subcommand)]
        pub command: Commands,
    }

    #[derive(Subcommand, Debug)]
    pub enum Commands {
        /// Synchronize subtitles to another subtitles
        Sync {
            /// Subtitles / movie file to synchronize with
            #[arg(long)]
            to: PathBuf,
            /// Subtitles that will be synchronized
            input: PathBuf,
            /// Output subtitle file
            out: PathBuf,
        },
        /// Mark detected speech as srt
        VadMarksAsSrt {
            /// Movie file to use
            movie: PathBuf,
            /// Output subtitle file
            out: PathBuf,
        },
    }
}

fn init_logging(debug: bool) {
    let mut logger = pretty_env_logger::formatted_builder();
    logger.parse_default_env();
    if debug {
        logger.filter_level(LevelFilter::Debug);
    }
    logger.init();
}

#[derive(Clone, Copy, Debug)]
struct Range {
    beg: f64,
    end: f64,
}

impl Range {
    fn len(&self) -> f64 {
        self.end - self.beg
    }

    fn midpoint(&self) -> f64 {
        self.beg.midpoint(self.end)
    }
}

#[derive(Clone, Debug)]
struct RectDomain {
    shift: Range,
    stretch: Range,
}

mod beg_alignment {
    use crate::RectDomain;
    // Calculate maximal value of max(1 - |A - to_beg|, 0), where A = from_beg * y + x, for y \in domain.stretch, x \in domain.shift
    pub fn max_match_in(domain: &RectDomain, from_beg: &f64, to_beg: &f64) -> f64 {
        let min = domain.stretch.beg * from_beg + domain.shift.beg;
        let max = domain.stretch.end * from_beg + domain.shift.end;
        match crate::KIND {
            "lin(1,1)" => {
                if max < *to_beg {
                    if to_beg - max < 1. {
                        1. - (to_beg - max)
                    } else {
                        0.
                    }
                } else if *to_beg < min {
                    if min - to_beg < 1. {
                        1. - (min - to_beg)
                    } else {
                        0.
                    }
                } else {
                    1.
                }
            }
            "lin(2,2)" => {
                if max < *to_beg {
                    if to_beg - max < 2. {
                        1. - (to_beg - max) / 2.
                    } else {
                        0.
                    }
                } else if *to_beg < min {
                    if min - to_beg < 2. {
                        1. - (min - to_beg) / 2.
                    } else {
                        0.
                    }
                } else {
                    1.
                }
            }
            "lin(2,0.5)" => {
                if max < *to_beg {
                    if to_beg - max < 2. {
                        1. - (to_beg - max) / 2.
                    } else {
                        0.
                    }
                } else if *to_beg < min {
                    if min - to_beg < 0.5 {
                        1. - (min - to_beg) * 2.
                    } else {
                        0.
                    }
                } else {
                    1.
                }
            }
            "sqr(1,1)" => {
                let x = if max < *to_beg {
                    *to_beg - max
                } else if *to_beg < min {
                    *to_beg - min
                } else {
                    return 1.;
                };
                0_f64.max(1. - x.powi(2))
            }
            "sqr(2,2)" => {
                let x = if max < *to_beg {
                    *to_beg - max
                } else if *to_beg < min {
                    *to_beg - min
                } else {
                    return 1.;
                };
                0_f64.max(1. - x.powi(2) / 4.)
            }
            "sqr(3,3)" => {
                let x = if max < *to_beg {
                    *to_beg - max
                } else if *to_beg < min {
                    *to_beg - min
                } else {
                    return 1.;
                };
                0_f64.max(1. - x.powi(2) / 9.)
            }
            "inv(2,1.1)" => {
                let x = if max < *to_beg {
                    *to_beg - max
                } else if *to_beg < min {
                    *to_beg - min
                } else {
                    return 1.;
                };
                0_f64.max(1.1 / (x.powi(2) + 1.) - 0.1)
            }
            "inv(2,2)" => {
                let x = if max < *to_beg {
                    *to_beg - max
                } else if *to_beg < min {
                    *to_beg - min
                } else {
                    return 1.;
                };
                0_f64.max(2. / (x.powi(2) + 1.) - 1.)
            }
            "inv(1,1.5)" => {
                let x = if max < *to_beg {
                    *to_beg - max
                } else if *to_beg < min {
                    min - *to_beg
                } else {
                    return 1.;
                };
                0_f64.max(1.5 / (x + 1.) - 0.5)
            }
            "inv(1,2)" => {
                let x = if max < *to_beg {
                    *to_beg - max
                } else if *to_beg < min {
                    min - *to_beg
                } else {
                    return 1.;
                };
                0_f64.max(2. / (x + 1.) - 1.)
            }
            "inv(1,3)" => {
                let x = if max < *to_beg {
                    *to_beg - max
                } else if *to_beg < min {
                    min - *to_beg
                } else {
                    return 1.;
                };
                0_f64.max(3. / (x + 1.) - 2.)
            }
            "poly" => {
                let x = if max < *to_beg {
                    *to_beg - max
                } else if *to_beg < min {
                    *to_beg - min
                } else {
                    return 1.;
                };
                0_f64.max(-0.424 * x.powi(4) + 0.327 * x.powi(3) - 0.71 * x.powi(2) + 1.)
            }
            _ => panic!(),
        }
    }
}

#[allow(unused)]
fn max_score_in_general_optimized_double_lcs<Src, Dest>(
    domain: &RectDomain,
    src: &[Src],
    dest: &[Dest],
    max_score_upper_bound: Option<f64>,
    mut calc_max_possible_match_in: impl FnMut(&RectDomain, &Src, &Dest) -> f64,
) -> f64 {
    if src.is_empty() || dest.is_empty() {
        return 0.;
    }
    let (l, r) = if dest.len() < src.len() {
        (0, src.len() - dest.len())
    } else {
        (dest.len() - src.len(), 0)
    };
    let min_len = min(src.len(), dest.len());
    let mut k = max(
        min_len - max_score_upper_bound.unwrap_or(min_len as f64) as usize,
        (l + r) / 3,
    ) * 4
        / 3
        + 2;
    let mut dp = vec![0_f64; src.len() + 1];
    loop {
        dp.fill(0.);
        for (j, elem) in dest.iter().enumerate() {
            let start = j.saturating_sub(l + k);
            let end = min(j + r + k, src.len());
            let mut diag = dp[start];
            for i in start..end {
                let next_diag = dp[i + 1];
                dp[i + 1] = dp[i + 1].max(dp[i]);
                if diag + 1.0 > dp[i + 1] {
                    dp[i + 1] =
                        dp[i + 1].max(diag + calc_max_possible_match_in(domain, &src[i], elem));
                }

                diag = next_diag;
            }
        }
        let score = dp[src.len()];
        if score >= min_len.saturating_sub(k) as f64 {
            return score;
        }
        k *= 2;
    }
}

/// Assumption is that for each j:
///   first(j) <= first(j + 1) and last(j) <= last(j + 1)
/// Where:
/// - first(j) = min{i where max_match(a_i, b_j) > 0}
/// - last(j) = max{i where max_match(a_i, b_j) > 0}
fn max_score_in_special_optimized_double_lcs<Src, Dest>(
    domain: &RectDomain,
    src: &[Src],
    dest: &[Dest],
    max_score_upper_bound: Option<f64>,
    mut calc_max_possible_match_in: impl FnMut(&RectDomain, &Src, &Dest) -> f64,
    mut this_and_all_prev_src_match_equal_zero: impl FnMut(&RectDomain, &Src, &Dest) -> bool,
    mut this_and_all_next_src_match_equal_zero: impl FnMut(&RectDomain, &Src, &Dest) -> bool,
) -> f64 {
    if src.is_empty() || dest.is_empty() {
        return 0.;
    }
    let (l, r) = if dest.len() < src.len() {
        (0, src.len() - dest.len())
    } else {
        (dest.len() - src.len(), 0)
    };
    let min_len = min(src.len(), dest.len());
    let mut k = max(
        min_len
            - max_score_upper_bound
                .unwrap_or(min_len as f64)
                .min(min_len as f64) as usize,
        (l + r) / 3,
    ) * 4
        / 3
        + 2;
    let mut dp = vec![0_f64; src.len() + 1];
    loop {
        dp.fill(0.);
        let mut non_zero_score_beg = 0;
        let mut non_zero_score_end = 0;
        let mut explored_more = false;
        for (j, dest_j) in dest.iter().enumerate() {
            while non_zero_score_beg < src.len()
                && this_and_all_prev_src_match_equal_zero(domain, &src[non_zero_score_beg], dest_j)
            {
                dp[non_zero_score_beg + 1] = dp[non_zero_score_beg + 1].max(dp[non_zero_score_beg]);
                non_zero_score_beg += 1;
            }
            non_zero_score_end = non_zero_score_end.max(non_zero_score_beg);
            while non_zero_score_end < src.len()
                && !this_and_all_next_src_match_equal_zero(domain, &src[non_zero_score_end], dest_j)
            {
                dp[non_zero_score_end + 1] = dp[non_zero_score_end + 1].max(dp[non_zero_score_end]);
                non_zero_score_end += 1;
            }
            let start = j.saturating_sub(l + k);
            let end = min(j + r + k, src.len());
            if non_zero_score_beg < non_zero_score_end
                && (start > non_zero_score_beg || end < non_zero_score_end)
            {
                explored_more = true;
            }
            let start = start.max(non_zero_score_beg);
            let end = end.min(non_zero_score_end);
            let mut diag = dp[start];
            for i in start..end {
                let next_diag = dp[i + 1];
                dp[i + 1] = dp[i + 1].max(dp[i]);
                if diag + 1.0 > dp[i + 1] {
                    dp[i + 1] =
                        dp[i + 1].max(diag + calc_max_possible_match_in(domain, &src[i], dest_j));
                }

                diag = next_diag;
            }
        }
        let score = dp[non_zero_score_end];
        if score >= min_len.saturating_sub(k) as f64 || !explored_more {
            return score;
        }
        k *= 2;
    }
}

const KIND: &str = "sqr(2,2)";

fn sorted(mut v: Vec<f64>) -> Vec<f64> {
    v.sort_by(|a, b| a.total_cmp(b));
    v
}

fn vad_marks(movie: &Path, out: &Path) -> anyhow::Result<()> {
    let StreamInfo {
        start_time,
        ..
    } = ffprobe::stream_info(movie, "a:0")?;
    let subtitles = Subtitles(
        voice_activity_detector::detect_voice_activity(movie, "a:0", start_time)?
            .into_iter()
            .enumerate()
            .map(|(i, std::range::Range { start, end })| Subtitle {
                beg: start,
                end,
                text: i.to_string(),
            })
            .collect(),
    );
    dbg!(subtitles.0.len());
    encoders::encode_subtitles_to_file(&subtitles, out)?;
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let args = <cli::Args as clap::Parser>::parse();
    init_logging(args.debug);

    let progress_bar = indicatif::ProgressBar::no_length()
        .with_style(indicatif::ProgressStyle::with_template("{msg}")?);

    let (to, input, out) = match args.command {
        cli::Commands::Sync { to, input, out } => (to, input, out),
        cli::Commands::VadMarksAsSrt { movie, out } => return vad_marks(&movie, &out),
    };

    let to_extension = to
        .extension()
        .map(|s| s.to_str().unwrap_or(""))
        .unwrap_or("");

    let to_begs = sorted(match to_extension.to_ascii_lowercase().as_str() {
        "srt" | "sub" => {
            progress_bar.set_message("Decoding target subtitles...");
            ffprobe::stream_packets_pts(&to, "s:0")?
        }
        ext if ext.starts_with("mkv") || ext.starts_with("mp4") || ext.starts_with("avi") => {
            let stream = match &to_extension[3..] {
                "" => "a:0",
                s => s.strip_prefix(":").unwrap_or(s),
            };
            progress_bar.set_message("Getting target stream info...");
            let StreamInfo {
                codec_type,
                start_time,
            } = ffprobe::stream_info(&to, stream)?;
            match codec_type.as_str() {
                "subtitle" => {
                    progress_bar.set_message("Decoding target subtitles...");
                    ffprobe::stream_packets_pts(&to, stream)?
                }
                "audio" => {
                    progress_bar.set_message("Recognizing speech fragments...");
                    voice_activity_detector::detect_voice_activity(&to, stream, start_time)?
                        .into_iter()
                        .map(|r| r.start)
                        .collect()
                }
                x => {
                    return Err(anyhow::format_err!(
                        "Unsupported codec_type = {x} of the stream: {stream}"
                    ));
                }
            }
        }
        _ => {
            return Err(anyhow::format_err!(
                "Unsupported --to extension: {to_extension}"
            ));
        }
    });

    dbg!(to_begs.len());

    progress_bar.set_message("Decoding input subtitles...");
    let input_subtitles = decoders::decode_subtitles_file(input)?.sorted();
    let from_begs: Vec<_> = sorted(input_subtitles.0.iter().map(|s| s.beg).collect());
    let max_from_beg = *from_begs.last().unwrap_or(&0.0);

    dbg!(from_begs.len());
    dbg!(max_from_beg);

    let calc_max_bound = |domain: &RectDomain, max_score_upper_bound: f64| {
        max_score_in_special_optimized_double_lcs(
            domain,
            &from_begs,
            &to_begs,
            Some(max_score_upper_bound),
            beg_alignment::max_match_in,
            |domain, from_beg, to_beg| match crate::KIND {
                "lin(1,1)" => from_beg * domain.stretch.end + domain.shift.end <= to_beg - 1.,
                "lin(2,2)" => from_beg * domain.stretch.end + domain.shift.end <= to_beg - 2.,
                "lin(2,0.5)" => from_beg * domain.stretch.end + domain.shift.end <= to_beg - 2.,
                "sqr(1,1)" => from_beg * domain.stretch.end + domain.shift.end <= to_beg - 1.,
                "sqr(2,2)" => from_beg * domain.stretch.end + domain.shift.end <= to_beg - 2.,
                "sqr(3,3)" => from_beg * domain.stretch.end + domain.shift.end <= to_beg - 3.,
                "inv(2,1.1)" => {
                    from_beg * domain.stretch.end + domain.shift.end <= to_beg - 3.16229
                }
                "inv(2,2)" => from_beg * domain.stretch.end + domain.shift.end <= to_beg - 1.,
                "inv(1,1.5)" => from_beg * domain.stretch.end + domain.shift.end <= to_beg - 2.,
                "inv(1,2)" => from_beg * domain.stretch.end + domain.shift.end <= to_beg - 1.,
                "inv(1,3)" => from_beg * domain.stretch.end + domain.shift.end <= to_beg - 0.5,
                "poly" => from_beg * domain.stretch.end + domain.shift.end <= to_beg - 3.176412,
                _ => panic!(),
            },
            |domain, from_beg, to_beg| match crate::KIND {
                "lin(1,1)" => to_beg + 1. <= from_beg * domain.stretch.beg + domain.shift.beg,
                "lin(2,2)" => to_beg + 2. <= from_beg * domain.stretch.beg + domain.shift.beg,
                "lin(2,0.5)" => to_beg + 0.5 <= from_beg * domain.stretch.beg + domain.shift.beg,
                "sqr(1,1)" => to_beg + 1. <= from_beg * domain.stretch.beg + domain.shift.beg,
                "sqr(2,2)" => to_beg + 2. <= from_beg * domain.stretch.beg + domain.shift.beg,
                "sqr(3,3)" => to_beg + 3. <= from_beg * domain.stretch.beg + domain.shift.beg,
                "inv(2,1.1)" => {
                    to_beg + 3.16229 <= from_beg * domain.stretch.beg + domain.shift.beg
                }
                "inv(2,2)" => to_beg + 1. <= from_beg * domain.stretch.beg + domain.shift.beg,
                "inv(1,1.5)" => to_beg + 2. <= from_beg * domain.stretch.beg + domain.shift.beg,
                "inv(1,2)" => to_beg + 1. <= from_beg * domain.stretch.beg + domain.shift.beg,
                "inv(1,3)" => to_beg + 0.5 <= from_beg * domain.stretch.beg + domain.shift.beg,
                "poly" => to_beg + 0.968362 <= from_beg * domain.stretch.beg + domain.shift.beg,
                _ => panic!(),
            },
        )
    };
    let do_split = |RectDomain { shift, stretch }: &RectDomain| {
        if shift.len() > stretch.len() * max_from_beg {
            let mid = shift.midpoint();
            [
                RectDomain {
                    shift: Range {
                        beg: shift.beg,
                        end: mid,
                    },
                    stretch: *stretch,
                },
                RectDomain {
                    shift: Range {
                        beg: mid,
                        end: shift.end,
                    },
                    stretch: *stretch,
                },
            ]
        } else {
            let mid = stretch.midpoint();
            [
                RectDomain {
                    shift: *shift,
                    stretch: Range {
                        beg: stretch.beg,
                        end: mid,
                    },
                },
                RectDomain {
                    shift: *shift,
                    stretch: Range {
                        beg: mid,
                        end: stretch.end,
                    },
                },
            ]
        }
    };
    let is_good_enough = |RectDomain { shift, stretch }: &RectDomain| {
        shift.len() + stretch.len() * max_from_beg < 0.001
    };

    let inv_from_len_x100 = 100. / from_begs.len() as f64;
    let inv_to_len_x100 = 100. / to_begs.len() as f64;
    let progress = |max_bound| {
        progress_bar.set_message(format!(
            "Optimal match <= {:.3}% from subs ({:.3}% sync target)",
            max_bound * inv_from_len_x100,
            max_bound * inv_to_len_x100,
        ));
    };

    const MIN_STRETCH: f64 = 0.25;
    const MAX_STRETCH: f64 = 4.0;
    const N: usize = 1;
    const POW: u32 = 1;

    let stretches_iter = [
        Range {
            beg: 1.0 - (1.0 - MIN_STRETCH) / N.pow(POW) as f64,
            end: 1.0,
        },
        Range {
            beg: 1.0,
            end: 1.0 + (MAX_STRETCH - 1.0) / N.pow(POW) as f64,
        },
    ]
    .into_iter()
    .chain((1..N).map(|i| Range {
        beg: 1.0 - (1.0 - MIN_STRETCH) / i.pow(POW) as f64,
        end: 1.0 - (1.0 - MIN_STRETCH) / (i + 1).pow(POW) as f64,
    }))
    .chain((1..N).map(|i| Range {
        beg: 1.0 + (MAX_STRETCH - 1.0) / (i + 1).pow(POW) as f64,
        end: 1.0 + (MAX_STRETCH - 1.0) / i.pow(POW) as f64,
    }));
    let min_to_beg = to_begs.first().cloned().unwrap_or(0.0);
    let max_to_beg = to_begs.last().cloned().unwrap_or(0.0);
    let min_from_beg = from_begs.first().cloned().unwrap_or(0.0);
    let max_from_beg = from_begs.last().cloned().unwrap_or(0.0);
    let (res_bound, res_domain) = solver::solve(
        stretches_iter.map(|stretch| RectDomain {
            shift: Range {
                beg: min_to_beg - stretch.end * max_from_beg,
                end: max_to_beg - stretch.beg * min_from_beg,
            },
            stretch,
        }),
        from_begs.len().min(to_begs.len()) as f64,
        calc_max_bound,
        do_split,
        is_good_enough,
        progress,
    );
    let shift = res_domain.shift.midpoint();
    let stretch = res_domain.stretch.midpoint();
    let optimal_score = calc_max_bound(
            &RectDomain {
                shift: Range {
                    beg: shift,
                    end: shift
                },
                stretch: Range {
                    beg: stretch,
                    end: stretch
                }
            },
            res_bound,
        );
    progress_bar.finish_with_message(format!(
        "Optimal match = {:.3}% from subs ({:.3}% sync target)",
        optimal_score * inv_from_len_x100,
        optimal_score * inv_to_len_x100,
    ));
    debug!("res {{ bound: {}, domain: {:?} }}", res_bound, res_domain);
    info!("stretch: {:.9}, shift: {:.4}", stretch, shift);
    info!(
        "[{KIND}] diff: at beg = {:.3}, at end = {:.3}",
        (*from_begs.first().unwrap_or(&0.0) * (stretch - 1.0) + shift),
        (*from_begs.last().unwrap_or(&0.0) * (stretch - 1.0) + shift)
    );

    let out_subtitles = Subtitles(
        input_subtitles
            .0
            .into_iter()
            .filter_map(|Subtitle { beg, end, text }| {
                let beg = beg * stretch + shift;
                let end = end * stretch + shift;
                if end <= 0. {
                    warn!(
                        "Dropping subtitles with negative time: {:.3}s -> {:.3}s, text: {}",
                        beg, end, text
                    );
                    None
                } else {
                    if beg < 0. {
                        warn!(
                        "Clamping subtitles that begin < 0s to start at 0: {:.3}s -> {:.3}s, text: {}", beg, end, text);
                    }
                    Some(Subtitle { beg: beg.max(0.), end, text })
                }
            })
            .collect(),
    );
    encoders::encode_subtitles_to_file(&out_subtitles, out)?;
    Ok(())
}
