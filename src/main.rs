use anyhow::{Context, Result};
use clap::Parser;
use colored::Colorize;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

// ─── CLI Definition ───────────────────────────────────────────────────────────

/// 📁 file-organizer — Automatically sort files into folders by extension.
#[derive(Parser, Debug)]
#[command(
    version,
    author,
    about,
    long_about = "Scans a directory and moves files into categorized subfolders\n\
                  (images/, documents/, videos/, audio/, archives/, code/, other/).\n\n\
                  Use --dry-run to preview changes without touching any files."
)]
struct Cli {
    /// Directory to organize
    #[arg(value_name = "PATH")]
    path: PathBuf,

    /// Preview what would be moved without making any changes
    #[arg(long, short = 'n')]
    dry_run: bool,

    /// Print each file operation as it happens
    #[arg(long, short)]
    verbose: bool,
}

// ─── File Categories ─────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Category {
    Images,
    Documents,
    Videos,
    Audio,
    Archives,
    Code,
    Other,
}

impl Category {
    fn from_extension(ext: &str) -> Self {
        match ext {
            "jpg" | "jpeg" | "png" | "gif" | "webp" | "svg" | "bmp" | "ico" | "tiff" | "raw"
            | "heic" => Self::Images,

            "pdf" | "doc" | "docx" | "txt" | "md" | "rtf" | "odt" | "xls" | "xlsx" | "csv"
            | "ppt" | "pptx" | "pages" | "numbers" | "keynote" => Self::Documents,

            "mp4" | "avi" | "mkv" | "mov" | "webm" | "flv" | "wmv" | "m4v" | "mpeg"
            | "mpg" => Self::Videos,

            "mp3" | "wav" | "flac" | "aac" | "ogg" | "m4a" | "wma" | "opus" | "aiff" => {
                Self::Audio
            }

            "zip" | "rar" | "tar" | "gz" | "7z" | "bz2" | "xz" | "tgz" | "zst" | "lz4" => {
                Self::Archives
            }

            "rs" | "py" | "js" | "ts" | "java" | "cpp" | "c" | "h" | "hpp" | "go" | "rb"
            | "php" | "swift" | "kt" | "cs" | "sh" | "bash" | "zsh" | "fish" | "lua"
            | "r" | "sql" | "html" | "css" | "scss" | "json" | "yaml" | "yml" | "toml"
            | "xml" | "vue" | "jsx" | "tsx" => Self::Code,

            _ => Self::Other,
        }
    }

    /// The subdirectory name for this category
    fn folder_name(&self) -> &'static str {
        match self {
            Self::Images => "images",
            Self::Documents => "documents",
            Self::Videos => "videos",
            Self::Audio => "audio",
            Self::Archives => "archives",
            Self::Code => "code",
            Self::Other => "other",
        }
    }

    /// Emoji prefix for display
    fn emoji(&self) -> &'static str {
        match self {
            Self::Images => "🖼️ ",
            Self::Documents => "📄",
            Self::Videos => "🎬",
            Self::Audio => "🎵",
            Self::Archives => "📦",
            Self::Code => "💻",
            Self::Other => "📁",
        }
    }

    /// Colored folder name for terminal output
    fn colored_name(&self) -> colored::ColoredString {
        let name = self.folder_name();
        match self {
            Self::Images => name.green().bold(),
            Self::Documents => name.blue().bold(),
            Self::Videos => name.magenta().bold(),
            Self::Audio => name.cyan().bold(),
            Self::Archives => name.yellow().bold(),
            Self::Code => name.truecolor(255, 140, 0).bold(), // orange
            Self::Other => name.white().dimmed(),
        }
    }
}

// ─── Core Logic ───────────────────────────────────────────────────────────────

/// A planned file move operation
struct FileMove {
    source: PathBuf,
    destination: PathBuf,
    category: Category,
    filename: String,
}

struct OrganizerResult {
    moves: Vec<FileMove>,
    skipped_dirs: usize,
    permission_errors: usize,
    already_in_place: usize,
}

fn gather_moves(root: &Path) -> Result<OrganizerResult> {
    let mut moves: Vec<FileMove> = Vec::new();
    let mut skipped_dirs = 0usize;
    let mut permission_errors = 0usize;
    let mut already_in_place = 0usize;

    // Canonical root so we can detect same-dir files
    let canonical_root = root
        .canonicalize()
        .with_context(|| format!("Cannot access directory: {}", root.display()))?;

    for entry_result in WalkDir::new(&canonical_root)
        .min_depth(1) // skip root itself
        .max_depth(1) // only immediate children (non-recursive by design)
        .into_iter()
    {
        let entry = match entry_result {
            Ok(e) => e,
            Err(e) => {
                eprintln!("{} {}", "⚠  Permission error:".red(), e);
                permission_errors += 1;
                continue;
            }
        };

        let path = entry.path().to_path_buf();

        // Skip directories
        if path.is_dir() {
            skipped_dirs += 1;
            continue;
        }

        // Skip hidden files (dotfiles)
        let filename = match path.file_name().and_then(|n| n.to_str()) {
            Some(name) => name.to_string(),
            None => continue,
        };
        if filename.starts_with('.') {
            skipped_dirs += 1; // count as "skipped"
            continue;
        }

        // Determine category from extension
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();

        let category = Category::from_extension(&ext);

        // Build destination path: root/<category>/<filename>
        let dest_dir = canonical_root.join(category.folder_name());
        let destination = dest_dir.join(&filename);

        // Skip files already in their target folder
        if path
            .parent()
            .map(|p| p == dest_dir)
            .unwrap_or(false)
        {
            already_in_place += 1;
            continue;
        }

        moves.push(FileMove {
            source: path,
            destination,
            category,
            filename,
        });
    }

    Ok(OrganizerResult {
        moves,
        skipped_dirs,
        permission_errors,
        already_in_place,
    })
}

fn print_dry_run_preview(result: &OrganizerResult) {
    if result.moves.is_empty() {
        println!("{}", "✨ Nothing to organize — directory is already tidy!".green());
        return;
    }

    println!(
        "\n{}  {} files to organize:\n",
        "🔍 DRY RUN".yellow().bold(),
        result.moves.len().to_string().bold()
    );

    // Group by category for the preview display
    let mut by_category: HashMap<&Category, Vec<&FileMove>> = HashMap::new();
    for m in &result.moves {
        by_category.entry(&m.category).or_default().push(m);
    }

    // Sort categories for deterministic output
    let mut sorted_cats: Vec<&Category> = by_category.keys().cloned().collect();
    sorted_cats.sort();

    for cat in sorted_cats {
        let files = &by_category[cat];
        println!(
            "  {}  {}{}  {} {} {}",
            cat.emoji(),
            cat.colored_name(),
            "/".dimmed(),
            "(".dimmed(),
            files.len().to_string().bold(),
            "files)".dimmed()
        );
        for m in *files {
            println!(
                "    {} {}",
                "→".dimmed(),
                m.filename.as_str().italic()
            );
        }
        println!();
    }

    // Summary footer
    let mut notes = Vec::new();
    if result.skipped_dirs > 0 {
        notes.push(format!(
            "skipped {} item(s)",
            result.skipped_dirs
        ));
    }
    if result.already_in_place > 0 {
        notes.push(format!(
            "{} already organized",
            result.already_in_place
        ));
    }
    if result.permission_errors > 0 {
        notes.push(format!(
            "{} permission error(s)",
            result.permission_errors
        )
        .red()
        .to_string());
    }

    if !notes.is_empty() {
        println!("  {}: {}", "Note".dimmed(), notes.join(", ").dimmed());
    }

    println!(
        "\n  {} Run without --dry-run to apply these changes.",
        "💡".yellow()
    );
}

fn perform_organize(result: OrganizerResult, verbose: bool) -> Result<usize> {
    // Track which directories we've created to avoid redundant calls
    let mut created_dirs: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    let mut moved_count = 0usize;
    let mut error_count = 0usize;

    for m in result.moves {
        let dest_dir = m
            .destination
            .parent()
            .expect("destination always has a parent");

        // Create target directory if needed
        if !created_dirs.contains(dest_dir) {
            if let Err(e) = fs::create_dir_all(dest_dir) {
                eprintln!(
                    "{} Could not create {}: {}",
                    "✗".red().bold(),
                    dest_dir.display(),
                    e
                );
                error_count += 1;
                continue;
            }
            created_dirs.insert(dest_dir.to_path_buf());
        }

        // Guard against overwriting an existing file
        if m.destination.exists() {
            eprintln!(
                "{} Skipping {} — destination already exists: {}",
                "⚠".yellow(),
                m.filename,
                m.destination.display()
            );
            continue;
        }

        // Atomic rename (same filesystem) — falls back to copy+delete for cross-device
        match atomic_move(&m.source, &m.destination) {
            Ok(()) => {
                if verbose {
                    println!(
                        "  {} {}  →  {}/{}",
                        "✔".green(),
                        m.filename.as_str().italic(),
                        m.category.colored_name(),
                        m.filename.as_str().italic()
                    );
                }
                moved_count += 1;
            }
            Err(e) => {
                eprintln!(
                    "{} Failed to move {}: {}",
                    "✗".red().bold(),
                    m.filename,
                    e
                );
                error_count += 1;
            }
        }
    }

    if error_count > 0 {
        eprintln!(
            "\n{} {} error(s) occurred during organization.",
            "⚠".yellow(),
            error_count
        );
    }

    Ok(moved_count)
}

/// Try fs::rename first; if it fails due to cross-device link, fall back to copy + delete.
fn atomic_move(src: &Path, dst: &Path) -> Result<()> {
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(e) if e.raw_os_error() == Some(18) => {
            // Error 18 = EXDEV (cross-device link) — copy then delete
            fs::copy(src, dst).with_context(|| {
                format!("Failed to copy {} to {}", src.display(), dst.display())
            })?;
            fs::remove_file(src)
                .with_context(|| format!("Copied but failed to remove original: {}", src.display()))
        }
        Err(e) => Err(e).with_context(|| {
            format!(
                "Failed to move {} → {}",
                src.display(),
                dst.display()
            )
        }),
    }
}

fn print_final_summary_stats(
    moved: usize,
    total: usize,
    folders: usize,
    skipped: usize,
    errors: usize,
) {
    if moved == 0 && total == 0 {
        println!("\n{}", "✨ Nothing to organize — directory is already tidy!".green());
        return;
    }

    if moved == 0 {
        println!(
            "\n{} No files were moved ({} already organized).",
            "ℹ️ ".cyan(),
            total
        );
        return;
    }

    println!(
        "\n{}  Organized {} file{} into {} folder{}!",
        "✅".green(),
        moved.to_string().green().bold(),
        if moved == 1 { "" } else { "s" },
        folders.to_string().green().bold(),
        if folders == 1 { "" } else { "s" },
    );

    let mut notes: Vec<String> = Vec::new();
    if skipped > 0 {
        notes.push(format!("skipped {skipped} item(s)"));
    }
    if errors > 0 {
        notes.push(format!("{errors} error(s)").red().to_string());
    }
    if !notes.is_empty() {
        println!("    {}", notes.join(", ").dimmed());
    }
}

// ─── Entry Point ──────────────────────────────────────────────────────────────

fn main() -> Result<()> {
    let cli = Cli::parse();

    // ── Validate the target path ──────────────────────────────────────────────
    let root = &cli.path;

    if !root.exists() {
        anyhow::bail!(
            "Path does not exist: {}",
            root.display().to_string().yellow()
        );
    }
    if !root.is_dir() {
        anyhow::bail!(
            "Path is not a directory: {}",
            root.display().to_string().yellow()
        );
    }

    let display_path = root.display().to_string();
    println!(
        "\n{} Scanning {}…",
        "📂".cyan(),
        display_path.cyan().bold()
    );

    // ── Gather moves ──────────────────────────────────────────────────────────
    let result = gather_moves(root)?;

    // ── Execute ───────────────────────────────────────────────────────────────
    if cli.dry_run {
        print_dry_run_preview(&result);
    } else {
        let total_files = result.moves.len();
        let folders_used: std::collections::HashSet<String> = result
            .moves
            .iter()
            .map(|m| m.category.folder_name().to_string())
            .collect();
        let skipped = result.skipped_dirs;
        let perms = result.permission_errors;

        let moved = perform_organize(result, cli.verbose)?;

        print_final_summary_stats(moved, total_files, folders_used.len(), skipped, perms);
    }

    println!();
    Ok(())
}
