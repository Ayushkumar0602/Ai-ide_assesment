use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

use async_trait::async_trait;
use chrono::Utc;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use crate::{
    domain::ChallengeDescriptor,
    ports::{ChallengeCatalogPort, LoadedChallengePackage, PracticeServiceError},
};

pub const DEFAULT_CHALLENGES_REPO_URL: &str =
    "https://github.com/Anirudhpahwa/ai-assisted-oa-practice.git";
pub const DEFAULT_SOLUTIONS_REPO_URL: &str =
    "https://github.com/Anirudhpahwa/ai-assisted-oa-practice-solutions.git";
pub const DEFAULT_INTERVIEW_PREP_REPO_URL: &str =
    "https://github.com/amigoscode/interview-prep.git";
pub const DEFAULT_AI_INTERVIEW_REPO_URL: &str = "https://github.com/Jessepelumi/AI_Interview.git";
pub const DEFAULT_TASKFLOW_REPO_URL: &str =
    "https://github.com/kamlesh0928/interview-assignment.git";
pub const DEFAULT_BANANAGRAM_REPO_URL: &str = "https://github.com/jmdann/bug-fix-interview.git";

pub struct GitHubPracticeCatalogAdapter {
    challenges_repo_url: String,
    solutions_repo_url: String,
    interview_prep_repo_url: String,
    ai_interview_repo_url: String,
    taskflow_repo_url: String,
    bananagram_repo_url: String,
    cache_root: PathBuf,
}

impl GitHubPracticeCatalogAdapter {
    #[must_use]
    pub fn from_env() -> Self {
        let cache_root = std::env::var("PRACTICE_CACHE_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(".platform-data/practice-cache"));
        let challenges_repo_url = std::env::var("PRACTICE_CHALLENGES_REPO")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_CHALLENGES_REPO_URL.to_string());
        let solutions_repo_url = std::env::var("PRACTICE_SOLUTIONS_REPO")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_SOLUTIONS_REPO_URL.to_string());
        let interview_prep_repo_url = std::env::var("PRACTICE_INTERVIEW_PREP_REPO")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_INTERVIEW_PREP_REPO_URL.to_string());
        let ai_interview_repo_url = std::env::var("PRACTICE_AI_INTERVIEW_REPO")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_AI_INTERVIEW_REPO_URL.to_string());
        let taskflow_repo_url = std::env::var("PRACTICE_TASKFLOW_REPO")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_TASKFLOW_REPO_URL.to_string());
        let bananagram_repo_url = std::env::var("PRACTICE_BANANAGRAM_REPO")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_BANANAGRAM_REPO_URL.to_string());
        Self {
            challenges_repo_url,
            solutions_repo_url,
            interview_prep_repo_url,
            ai_interview_repo_url,
            taskflow_repo_url,
            bananagram_repo_url,
            cache_root,
        }
    }

    fn challenges_dir(&self) -> PathBuf {
        self.cache_root.join("challenges")
    }

    fn solutions_dir(&self) -> PathBuf {
        self.cache_root.join("solutions")
    }

    fn interview_prep_dir(&self) -> PathBuf {
        self.cache_root.join("interview-prep")
    }

    fn ai_interview_dir(&self) -> PathBuf {
        self.cache_root.join("ai-interview")
    }

    fn taskflow_dir(&self) -> PathBuf {
        self.cache_root.join("taskflow-assignment")
    }

    fn bananagram_dir(&self) -> PathBuf {
        self.cache_root.join("bananagram-bugfix")
    }

    fn prepared_dir(&self) -> PathBuf {
        self.cache_root.join("prepared")
    }

    fn ensure_cloned_blocking(&self) -> Result<(), PracticeServiceError> {
        fs::create_dir_all(&self.cache_root).map_err(|e| {
            PracticeServiceError::Storage(format!("failed creating practice cache dir: {e}"))
        })?;
        sync_git_repo(&self.challenges_repo_url, &self.challenges_dir())?;
        sync_git_repo(&self.solutions_repo_url, &self.solutions_dir())?;
        if let Err(err) = sync_git_repo(&self.interview_prep_repo_url, &self.interview_prep_dir()) {
            tracing::warn!(error = %err, "failed syncing interview-prep repo; keeping existing cache");
        } else {
            fetch_interview_prep_solution_branches(&self.interview_prep_dir());
        }
        if let Err(err) = sync_git_repo(&self.ai_interview_repo_url, &self.ai_interview_dir()) {
            tracing::warn!(error = %err, "failed syncing AI_Interview repo; keeping existing cache");
        }
        if let Err(err) = sync_git_repo(&self.taskflow_repo_url, &self.taskflow_dir()) {
            tracing::warn!(error = %err, "failed syncing TaskFlow repo; keeping existing cache");
        }
        if let Err(err) = sync_git_repo(&self.bananagram_repo_url, &self.bananagram_dir()) {
            tracing::warn!(error = %err, "failed syncing Bananagram repo; keeping existing cache");
        }
        Ok(())
    }
}

#[async_trait]
impl ChallengeCatalogPort for GitHubPracticeCatalogAdapter {
    async fn fetch_all_challenges(
        &self,
    ) -> Result<Vec<LoadedChallengePackage>, PracticeServiceError> {
        let challenges_url = self.challenges_repo_url.clone();
        let challenges_dir = self.challenges_dir();
        let solutions_dir = self.solutions_dir();
        let interview_url = self.interview_prep_repo_url.clone();
        let interview_dir = self.interview_prep_dir();
        let ai_interview_url = self.ai_interview_repo_url.clone();
        let ai_interview_dir = self.ai_interview_dir();
        let taskflow_url = self.taskflow_repo_url.clone();
        let taskflow_dir = self.taskflow_dir();
        let bananagram_url = self.bananagram_repo_url.clone();
        let bananagram_dir = self.bananagram_dir();
        let prepared_dir = self.prepared_dir();
        let cache_root = self.cache_root.clone();
        let solutions_url = self.solutions_repo_url.clone();

        tokio::task::spawn_blocking(move || {
            fs::create_dir_all(&cache_root).map_err(|e| {
                PracticeServiceError::Storage(format!("failed creating practice cache dir: {e}"))
            })?;
            sync_git_repo(&challenges_url, &challenges_dir)?;
            sync_git_repo(&solutions_url, &solutions_dir)?;

            let mut entries: Vec<PathBuf> = fs::read_dir(&challenges_dir)
                .map_err(|e| {
                    PracticeServiceError::Storage(format!("failed reading challenges dir: {e}"))
                })?
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| {
                    p.is_dir()
                        && p.file_name()
                            .and_then(|s| s.to_str())
                            .is_some_and(|n| n.starts_with("mock-"))
                })
                .collect();
            entries.sort();

            let mut out = Vec::with_capacity(entries.len() + 7);
            for mock_dir in entries {
                let Some(slug) = mock_dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_string)
                else {
                    continue;
                };
                let readme = fs::read_to_string(mock_dir.join("README.md")).unwrap_or_default();
                let ai_rules =
                    fs::read_to_string(mock_dir.join("AI_ASSISTANT_RULES.md")).unwrap_or_default();
                let solution = fs::read_to_string(solutions_dir.join(&slug).join("SOLUTION.md"))
                    .unwrap_or_default();

                let (title, summary) = parse_readme_title_and_summary(&slug, &readme);
                let stack = detect_stack(&mock_dir);
                let test_count = estimate_test_count(&mock_dir, &stack);
                let zip_bytes = zip_directory(&mock_dir)?;

                out.push(LoadedChallengePackage {
                    descriptor: ChallengeDescriptor {
                        slug,
                        title,
                        domain_summary: summary,
                        stack,
                        test_count,
                        duration_minutes: 60,
                        source_repo: challenges_url.clone(),
                        readme_markdown: readme,
                        ai_rules_markdown: ai_rules,
                        solution_markdown: solution,
                        control_plane_assessment_id: None,
                        control_plane_version_id: None,
                        repo_digest: String::new(),
                        synced_at: Utc::now(),
                    },
                    zip_bytes,
                });
            }

            if let Err(err) = sync_git_repo(&interview_url, &interview_dir) {
                tracing::warn!(error = %err, "skipping interview-prep sync failure");
            } else {
                fetch_interview_prep_solution_branches(&interview_dir);
            }
            if interview_dir.is_dir() {
                out.extend(build_interview_prep_challenges(
                    &interview_dir,
                    &prepared_dir,
                    &interview_url,
                )?);
            }

            if let Err(err) = sync_git_repo(&ai_interview_url, &ai_interview_dir) {
                tracing::warn!(error = %err, "skipping AI_Interview sync failure");
            }
            if ai_interview_dir.is_dir() {
                out.extend(build_ai_interview_challenges(
                    &ai_interview_dir,
                    &prepared_dir,
                    &ai_interview_url,
                )?);
            }

            if let Err(err) = sync_git_repo(&taskflow_url, &taskflow_dir) {
                tracing::warn!(error = %err, "skipping TaskFlow sync failure");
            }
            if taskflow_dir.is_dir()
                && let Some(pkg) =
                    build_taskflow_challenge(&taskflow_dir, &prepared_dir, &taskflow_url)?
            {
                out.push(pkg);
            }

            if let Err(err) = sync_git_repo(&bananagram_url, &bananagram_dir) {
                tracing::warn!(error = %err, "skipping Bananagram sync failure");
            }
            if bananagram_dir.is_dir()
                && let Some(pkg) =
                    build_bananagram_challenge(&bananagram_dir, &prepared_dir, &bananagram_url)?
            {
                out.push(pkg);
            }

            Ok(out)
        })
        .await
        .map_err(|e| PracticeServiceError::Storage(format!("catalog worker failed: {e}")))?
    }

    async fn package_challenge_zip(&self, slug: &str) -> Result<Vec<u8>, PracticeServiceError> {
        let dir = self.challenges_dir().join(slug);
        if dir.is_dir() {
            let _ = self.ensure_cloned_blocking();
            return tokio::task::spawn_blocking(move || zip_directory(&dir))
                .await
                .map_err(|e| PracticeServiceError::Storage(format!("zip worker failed: {e}")))?;
        }
        let prepared = self.prepared_dir().join(slug);
        if prepared.is_dir() {
            return tokio::task::spawn_blocking(move || zip_directory(&prepared))
                .await
                .map_err(|e| PracticeServiceError::Storage(format!("zip worker failed: {e}")))?;
        }

        let challenges_url = self.challenges_repo_url.clone();
        let solutions_url = self.solutions_repo_url.clone();
        let interview_url = self.interview_prep_repo_url.clone();
        let ai_interview_url = self.ai_interview_repo_url.clone();
        let taskflow_url = self.taskflow_repo_url.clone();
        let bananagram_url = self.bananagram_repo_url.clone();
        let cache_root = self.cache_root.clone();
        let cdir = self.challenges_dir();
        let sdir = self.solutions_dir();
        let idir = self.interview_prep_dir();
        let aidir = self.ai_interview_dir();
        let tdir = self.taskflow_dir();
        let bdir = self.bananagram_dir();
        let pdir = self.prepared_dir();
        let slug_owned = slug.to_string();
        tokio::task::spawn_blocking(move || {
            fs::create_dir_all(&cache_root).map_err(|e| {
                PracticeServiceError::Storage(format!("failed creating practice cache: {e}"))
            })?;
            sync_git_repo(&challenges_url, &cdir)?;
            sync_git_repo(&solutions_url, &sdir)?;
            let target = cdir.join(&slug_owned);
            if target.is_dir() {
                return zip_directory(&target);
            }
            if let Err(err) = sync_git_repo(&interview_url, &idir) {
                tracing::warn!(error = %err, "interview-prep sync failed during zip lookup");
            } else {
                fetch_interview_prep_solution_branches(&idir);
            }
            if idir.is_dir() {
                let _ = build_interview_prep_challenges(&idir, &pdir, &interview_url)?;
            }
            if let Err(err) = sync_git_repo(&ai_interview_url, &aidir) {
                tracing::warn!(error = %err, "AI_Interview sync failed during zip lookup");
            }
            if aidir.is_dir() {
                let _ = build_ai_interview_challenges(&aidir, &pdir, &ai_interview_url)?;
            }
            if let Err(err) = sync_git_repo(&taskflow_url, &tdir) {
                tracing::warn!(error = %err, "TaskFlow sync failed during zip lookup");
            }
            if tdir.is_dir() {
                let _ = build_taskflow_challenge(&tdir, &pdir, &taskflow_url)?;
            }
            if let Err(err) = sync_git_repo(&bananagram_url, &bdir) {
                tracing::warn!(error = %err, "Bananagram sync failed during zip lookup");
            }
            if bdir.is_dir() {
                let _ = build_bananagram_challenge(&bdir, &pdir, &bananagram_url)?;
            }
            let prep_target = pdir.join(&slug_owned);
            if prep_target.is_dir() {
                return zip_directory(&prep_target);
            }
            Err(PracticeServiceError::Upstream(format!(
                "challenge directory '{slug_owned}' not found in repository"
            )))
        })
        .await
        .map_err(|e| PracticeServiceError::Storage(format!("zip task failed: {e}")))?
    }
}

fn sync_git_repo(repo_url: &str, dest: &Path) -> Result<(), PracticeServiceError> {
    if dest.join(".git").exists() {
        let fetch = Command::new("git")
            .args(["-C", &dest.to_string_lossy(), "pull", "--ff-only"])
            .output();
        if let Ok(out) = fetch
            && out.status.success()
        {
            return Ok(());
        }
        // Keep existing cached clone if offline pull fails temporarily.
        return Ok(());
    }

    if dest.exists() {
        let _ = fs::remove_dir_all(dest);
    }
    let output = Command::new("git")
        .args(["clone", "--depth", "1", repo_url, &dest.to_string_lossy()])
        .output()
        .map_err(|e| PracticeServiceError::Upstream(format!("git clone failed to start: {e}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(PracticeServiceError::Upstream(format!(
            "git clone '{repo_url}' failed: {stderr}"
        )));
    }
    Ok(())
}

fn parse_readme_title_and_summary(slug: &str, readme: &str) -> (String, String) {
    let mut title = slug
        .split('-')
        .map(|w| {
            let mut ch = w.chars();
            match ch.next() {
                None => String::new(),
                Some(first) => first.to_uppercase().collect::<String>() + ch.as_str(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ");

    let mut summary_lines = Vec::new();
    let mut seen_title = false;
    for raw_line in readme.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            if !summary_lines.is_empty() {
                break;
            }
            continue;
        }
        if let Some(h1) = line.strip_prefix("# ")
            && !seen_title
        {
            title = h1.trim().to_string();
            seen_title = true;
            continue;
        }
        if line.starts_with('#') || line.starts_with("```") {
            if !summary_lines.is_empty() {
                break;
            }
            continue;
        }
        summary_lines.push(line.to_string());
        if summary_lines.len() >= 3 {
            break;
        }
    }

    let summary = if summary_lines.is_empty() {
        "Multi-file debugging assessment challenge with reproducible public test suite.".to_string()
    } else {
        summary_lines.join(" ")
    };

    (title, summary)
}

fn detect_stack(dir: &Path) -> String {
    if dir.join("pom.xml").exists() || dir.join("mvnw").exists() {
        let pom = fs::read_to_string(dir.join("pom.xml"))
            .unwrap_or_default()
            .to_ascii_lowercase();
        if pom.contains("spring-boot") || pom.contains("spring-web") || pom.contains("javalin") {
            "Spring Boot".to_string()
        } else {
            "Java 21".to_string()
        }
    } else if dir.join("test.sh").exists() {
        "C++".to_string()
    } else if dir.join("manage.py").exists() {
        "Django".to_string()
    } else if dir.join("requirements.txt").exists() || dir.join("pytest.ini").exists() {
        "Python".to_string()
    } else if dir.join("package.json").exists() {
        "Node.js".to_string()
    } else {
        "Multi-Stack".to_string()
    }
}

fn estimate_test_count(dir: &Path, stack: &str) -> u32 {
    let mut count = 0u32;
    let mut stack_dirs = vec![dir.to_path_buf()];
    while let Some(cur) = stack_dirs.pop() {
        let Ok(rd) = fs::read_dir(&cur) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if matches!(name, ".git" | "node_modules" | "target" | "__pycache__") {
                continue;
            }
            if p.is_dir() {
                stack_dirs.push(p);
                continue;
            }
            let Ok(text) = fs::read_to_string(&p) else {
                continue;
            };
            match stack {
                "Django" | "Python"
                    if (name.starts_with("test") || name == "tests.py")
                        && name.ends_with(".py") =>
                {
                    count += u32::try_from(text.matches("def test_").count()).unwrap_or(0);
                }
                "Spring Boot" | "Java 21" if name.ends_with(".java") && name.contains("Test") => {
                    count += u32::try_from(
                        text.matches("@Test").count() + text.matches("@ParameterizedTest").count(),
                    )
                    .unwrap_or(0);
                }
                "Node.js" if name.contains(".test.") => {
                    count += u32::try_from(text.matches("test(").count()).unwrap_or(0);
                    count += u32::try_from(text.matches("it(").count()).unwrap_or(0);
                }
                "C++" if name.contains("test") && name.ends_with(".cpp") => {
                    count += u32::try_from(text.matches("TEST(").count()).unwrap_or(0);
                    count += u32::try_from(text.matches("run_test(").count()).unwrap_or(0);
                }
                _ => {}
            }
        }
    }
    count.max(1)
}

fn zip_directory(root: &Path) -> Result<Vec<u8>, PracticeServiceError> {
    let mut buffer = std::io::Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut buffer);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        write_dir_recursive(root, root, &mut zip, options)?;
        zip.finish()
            .map_err(|e| PracticeServiceError::Storage(format!("zip finish error: {e}")))?;
    }
    Ok(buffer.into_inner())
}

fn write_dir_recursive(
    base: &Path,
    cur: &Path,
    zip: &mut ZipWriter<&mut std::io::Cursor<Vec<u8>>>,
    options: SimpleFileOptions,
) -> Result<(), PracticeServiceError> {
    let mut entries: Vec<PathBuf> = fs::read_dir(cur)
        .map_err(|e| PracticeServiceError::Storage(format!("read_dir error: {e}")))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    entries.sort();

    for path in entries {
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if matches!(
            name,
            ".git"
                | ".venv"
                | ".solutions"
                | "node_modules"
                | "target"
                | "__pycache__"
                | ".pytest_cache"
                | ".DS_Store"
        ) || name.starts_with("db.sqlite3")
        {
            continue;
        }
        if path.is_dir() {
            write_dir_recursive(base, &path, zip, options)?;
            continue;
        }
        let Ok(rel) = path.strip_prefix(base) else {
            continue;
        };
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        let bytes = fs::read(&path).map_err(|e| {
            PracticeServiceError::Storage(format!("read file {rel_str} failed: {e}"))
        })?;
        zip.start_file(&rel_str, options)
            .map_err(|e| PracticeServiceError::Storage(format!("zip start_file failed: {e}")))?;
        zip.write_all(&bytes)
            .map_err(|e| PracticeServiceError::Storage(format!("zip write failed: {e}")))?;
    }
    Ok(())
}

fn fetch_interview_prep_solution_branches(repo_dir: &Path) {
    let _ = Command::new("git")
        .args([
            "-C",
            &repo_dir.to_string_lossy(),
            "fetch",
            "--depth",
            "1",
            "origin",
            "solutions/fix-the-service:refs/remotes/origin/solutions/fix-the-service",
            "solutions/tenancy-application:refs/remotes/origin/solutions/tenancy-application",
            "solutions/karat-drills:refs/remotes/origin/solutions/karat-drills",
        ])
        .output();
}

struct KaratPackSpec<'a> {
    slug: &'a str,
    title: &'a str,
    summary: &'a str,
    drills: &'a [&'a str],
    duration_minutes: u32,
}

const KARAT_PACKS: &[KaratPackSpec<'_>] = &[
    KaratPackSpec {
        slug: "java-karat-01-core",
        title: "Java 21 Karat I: Access, Banking & Licenses",
        summary: "Four real Karat backend drills (`access`, `bank`, `licenses`, `payments`): fix precision, balance accounting, rank checks, and license allocation bugs, then implement Part 2 methods.",
        drills: &["access", "bank", "licenses", "payments"],
        duration_minutes: 60,
    },
    KaratPackSpec {
        slug: "java-karat-02-ops",
        title: "Java 21 Karat II: Clinic, Devices, Equipment & Gym",
        summary: "Four stateful backend drills (`clinic`, `devices`, `equipment`, `gym`): repair conversion rates, appointment filtering, slot collisions, and state transition validation.",
        drills: &["clinic", "devices", "equipment", "gym"],
        duration_minutes: 60,
    },
    KaratPackSpec {
        slug: "java-karat-03-platforms",
        title: "Java 21 Karat III: Alerts, Delivery, Games & Music",
        summary: "Four backend domain drills (`alerts`, `fooddelivery`, `games`, `music`): fix alert predicates, order lifecycle statuses, match scoring, and unique playback statistics.",
        drills: &["alerts", "fooddelivery", "games", "music"],
        duration_minutes: 50,
    },
    KaratPackSpec {
        slug: "java-karat-04-data",
        title: "Java 21 Karat IV: Compute, CRM & Stock Ledger",
        summary: "Four data-intensive backend drills (`compute`, `crm`, `stockledger`, `stocks`): fix empty-stream guards, timestamp staleness, deduplication, and capacity tracking bugs.",
        drills: &["compute", "crm", "stockledger", "stocks"],
        duration_minutes: 60,
    },
    KaratPackSpec {
        slug: "java-karat-05-messaging",
        title: "Java 21 Karat V: Notifications, Snippets & Sync Queue",
        summary: "Three backend reliability drills (`notifications`, `snippets`, `syncqueue`): resolve stream mapping bugs, comparator/record edge cases, and async sync queue ordering.",
        drills: &["notifications", "snippets", "syncqueue"],
        duration_minutes: 45,
    },
];

fn build_interview_prep_challenges(
    interview_dir: &Path,
    prepared_dir: &Path,
    source_repo_url: &str,
) -> Result<Vec<LoadedChallengePackage>, PracticeServiceError> {
    fs::create_dir_all(prepared_dir)
        .map_err(|e| PracticeServiceError::Storage(format!("failed creating prepared dir: {e}")))?;
    let mut packages = Vec::new();
    let default_rules = "You are assisting a candidate on a timed Java 21 + Maven assessment.\n\
        - Read the README, specs, and failing tests before suggesting fixes.\n\
        - Keep edits clean and localized under `src/main/java`.\n\
        - Do not edit files under `src/test/java` or `pom.xml` (locked grading assets).\n\
        - Verify fixes with `run_public_tests` (`mvn test`).\n";

    // 1. java-fix-the-service
    let fix_src = interview_dir.join("java/fix-the-service");
    if fix_src.is_dir() {
        let dest = prepared_dir.join("java-fix-the-service");
        prepare_clean_java_dir(&fix_src, &dest)?;
        let readme = prepend_java_runtime_banner(
            "Java 21: Fix the Delivery Service (Glovo Round)",
            &fs::read_to_string(dest.join("README.md")).unwrap_or_default(),
        );
        fs::write(dest.join("README.md"), &readme).map_err(|e| {
            PracticeServiceError::Storage(format!("write fix-the-service README: {e}"))
        })?;
        fs::write(dest.join("AI_ASSISTANT_RULES.md"), default_rules).map_err(|e| {
            PracticeServiceError::Storage(format!("write fix-the-service rules: {e}"))
        })?;
        let sol = extract_git_branch_solution(
            interview_dir,
            "origin/solutions/fix-the-service",
            "java/fix-the-service/src/main",
        );
        packages.push(LoadedChallengePackage {
            descriptor: ChallengeDescriptor {
                slug: "java-fix-the-service".to_string(),
                title: "Java 21: Delivery Fee Service Bugfix (Glovo)".to_string(),
                domain_summary: "Fix 4 intentional pricing, rounding, peak-window, and discount bugs in DeliveryFeeService (Java 21 + JUnit 5, unit tests only — no preview needed).".to_string(),
                stack: "Java 21".to_string(),
                test_count: estimate_test_count(&dest, "Java 21"),
                duration_minutes: 45,
                source_repo: source_repo_url.to_string(),
                readme_markdown: readme,
                ai_rules_markdown: default_rules.to_string(),
                solution_markdown: sol,
                control_plane_assessment_id: None,
                control_plane_version_id: None,
                repo_digest: String::new(),
                synced_at: Utc::now(),
            },
            zip_bytes: zip_directory(&dest)?,
        });
    }

    // 2. java-tenancy-application
    let ten_src = interview_dir.join("java/tenancy-application");
    if ten_src.is_dir() {
        let dest = prepared_dir.join("java-tenancy-application");
        prepare_clean_java_dir(&ten_src, &dest)?;
        let readme = prepend_java_runtime_banner(
            "Java 21: UK Lettings Tenancy Application Workflow",
            &fs::read_to_string(dest.join("README.md")).unwrap_or_default(),
        );
        fs::write(dest.join("README.md"), &readme)
            .map_err(|e| PracticeServiceError::Storage(format!("write tenancy README: {e}")))?;
        fs::write(dest.join("AI_ASSISTANT_RULES.md"), default_rules)
            .map_err(|e| PracticeServiceError::Storage(format!("write tenancy rules: {e}")))?;
        let sol_doc = git_show_file(
            interview_dir,
            "origin/solutions/tenancy-application:java/tenancy-application/SOLUTION.md",
        );
        let sol_diff = extract_git_branch_solution(
            interview_dir,
            "origin/solutions/tenancy-application",
            "java/tenancy-application/src/main",
        );
        let solution = if sol_doc.is_empty() {
            sol_diff
        } else {
            format!("{sol_doc}\n\n---\n\n{sol_diff}")
        };
        packages.push(LoadedChallengePackage {
            descriptor: ChallengeDescriptor {
                slug: "java-tenancy-application".to_string(),
                title: "Java 21: Tenancy Application Domain & State Machine".to_string(),
                domain_summary: "UK lettings workflow exercise: fix 4 failing validation tests (date bounds, duplicate/invalid email, age), repair transition logic, and pass all 22 JUnit 5 tests.".to_string(),
                stack: "Java 21".to_string(),
                test_count: estimate_test_count(&dest, "Java 21"),
                duration_minutes: 90,
                source_repo: source_repo_url.to_string(),
                readme_markdown: readme,
                ai_rules_markdown: default_rules.to_string(),
                solution_markdown: solution,
                control_plane_assessment_id: None,
                control_plane_version_id: None,
                repo_digest: String::new(),
                synced_at: Utc::now(),
            },
            zip_bytes: zip_directory(&dest)?,
        });
    }

    // 3. Five focused Karat Backend Java 21 packs (from java/karat-drills)
    let karat_src = interview_dir.join("java/karat-drills");
    if karat_src.is_dir() && karat_src.join("pom.xml").is_file() {
        let tasks_md = fs::read_to_string(karat_src.join("INTERVIEW_TASKS.md")).unwrap_or_default();
        for spec in KARAT_PACKS {
            let dest = prepared_dir.join(spec.slug);
            if dest.exists() {
                let _ = fs::remove_dir_all(&dest);
            }
            fs::create_dir_all(&dest).map_err(|e| {
                PracticeServiceError::Storage(format!("create karat pack dir failed: {e}"))
            })?;
            fs::copy(karat_src.join("pom.xml"), dest.join("pom.xml")).map_err(|e| {
                PracticeServiceError::Storage(format!("copy karat pom.xml failed: {e}"))
            })?;
            for drill in spec.drills {
                let main_src = karat_src
                    .join("src/main/java/com/amigoscode/karat")
                    .join(drill);
                let main_dst = dest.join("src/main/java/com/amigoscode/karat").join(drill);
                if main_src.is_dir() {
                    copy_dir_all(&main_src, &main_dst)?;
                }
                let test_src = karat_src
                    .join("src/test/java/com/amigoscode/karat")
                    .join(drill);
                let test_dst = dest.join("src/test/java/com/amigoscode/karat").join(drill);
                if test_src.is_dir() {
                    copy_dir_all(&test_src, &test_dst)?;
                    strip_disabled_in_dir(&test_dst)?;
                }
            }
            let drill_list = spec
                .drills
                .iter()
                .map(|d| format!("- `src/main/java/com/amigoscode/karat/{d}/` (tests under `src/test/java/com/amigoscode/karat/{d}/`)"))
                .collect::<Vec<_>>()
                .join("\n");
            let spec_excerpt = extract_karat_tasks_for_drills(&tasks_md, spec.drills);
            let readme = format!(
                "# {}\n\n\
                 **Runtime:** Java 21 + Maven (`mvn test`) • **Preview:** Not required (unit-test backend suite)\n\n\
                 {}\n\n\
                 ## Packages Included\n\n{}\n\n\
                 ## Goal\n\n\
                 1. Run tests (`Run Tests` button or `mvn test` in Terminal) — Part 1 tests fail due to planted bugs, and Part 2 tests fail where stub methods throw `UnsupportedOperationException`.\n\
                 2. Read each service Javadoc & test file, fix Part 1 bugs, and implement the Part 2 methods cleanly under `src/main/java`.\n\
                 3. Do not modify files under `src/test/java` or `pom.xml`.\n\n\
                 {}",
                spec.title, spec.summary, drill_list, spec_excerpt
            );
            fs::write(dest.join("README.md"), &readme).map_err(|e| {
                PracticeServiceError::Storage(format!("write karat README failed: {e}"))
            })?;
            fs::write(dest.join("AI_ASSISTANT_RULES.md"), default_rules).map_err(|e| {
                PracticeServiceError::Storage(format!("write karat rules failed: {e}"))
            })?;

            let mut sol_sections = Vec::new();
            for drill in spec.drills {
                let prefix =
                    format!("java/karat-drills/src/main/java/com/amigoscode/karat/{drill}");
                let diff = extract_git_branch_solution(
                    interview_dir,
                    "origin/solutions/karat-drills",
                    &prefix,
                );
                if !diff.is_empty() {
                    sol_sections.push(format!("### Drill: `{drill}`\n\n{diff}"));
                }
            }
            packages.push(LoadedChallengePackage {
                descriptor: ChallengeDescriptor {
                    slug: spec.slug.to_string(),
                    title: spec.title.to_string(),
                    domain_summary: spec.summary.to_string(),
                    stack: "Java 21".to_string(),
                    test_count: estimate_test_count(&dest, "Java 21"),
                    duration_minutes: spec.duration_minutes,
                    source_repo: source_repo_url.to_string(),
                    readme_markdown: readme,
                    ai_rules_markdown: default_rules.to_string(),
                    solution_markdown: sol_sections.join("\n\n"),
                    control_plane_assessment_id: None,
                    control_plane_version_id: None,
                    repo_digest: String::new(),
                    synced_at: Utc::now(),
                },
                zip_bytes: zip_directory(&dest)?,
            });
        }
    }

    Ok(packages)
}

fn prepare_clean_java_dir(src: &Path, dest: &Path) -> Result<(), PracticeServiceError> {
    if dest.exists() {
        let _ = fs::remove_dir_all(dest);
    }
    copy_dir_all(src, dest)?;
    for rel in [".mvn", "mvnw", "mvnw.cmd", "SOLUTION.md"] {
        let p = dest.join(rel);
        if p.is_dir() {
            let _ = fs::remove_dir_all(p);
        } else if p.is_file() {
            let _ = fs::remove_file(p);
        }
    }
    Ok(())
}

fn copy_dir_all(src: &Path, dst: &Path) -> Result<(), PracticeServiceError> {
    fs::create_dir_all(dst).map_err(|e| {
        PracticeServiceError::Storage(format!("mkdir {} failed: {e}", dst.display()))
    })?;
    let entries = fs::read_dir(src).map_err(|e| {
        PracticeServiceError::Storage(format!("readdir {} failed: {e}", src.display()))
    })?;
    for entry in entries.flatten() {
        let p = entry.path();
        let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if matches!(
            name,
            ".git"
                | ".venv"
                | ".solutions"
                | "target"
                | "__pycache__"
                | ".pytest_cache"
                | ".DS_Store"
        ) || name.starts_with("db.sqlite3")
        {
            continue;
        }
        let target = dst.join(name);
        if p.is_dir() {
            copy_dir_all(&p, &target)?;
        } else {
            fs::copy(&p, &target).map_err(|e| {
                PracticeServiceError::Storage(format!("copy {} failed: {e}", p.display()))
            })?;
        }
    }
    Ok(())
}

pub(crate) fn strip_disabled_annotations(src: &str) -> String {
    src.lines()
        .filter(|line| {
            let trimmed = line.trim_start();
            !trimmed.starts_with("@Disabled")
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

fn strip_disabled_in_dir(dir: &Path) -> Result<(), PracticeServiceError> {
    let entries = fs::read_dir(dir).map_err(|e| {
        PracticeServiceError::Storage(format!("readdir {} failed: {e}", dir.display()))
    })?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            strip_disabled_in_dir(&p)?;
        } else if p.extension().and_then(|e| e.to_str()) == Some("java") {
            let content = fs::read_to_string(&p).map_err(|e| {
                PracticeServiceError::Storage(format!("read {} failed: {e}", p.display()))
            })?;
            let cleaned = strip_disabled_annotations(&content);
            fs::write(&p, cleaned).map_err(|e| {
                PracticeServiceError::Storage(format!("write {} failed: {e}", p.display()))
            })?;
        }
    }
    Ok(())
}

fn prepend_java_runtime_banner(title: &str, readme: &str) -> String {
    format!(
        "> **Platform Runtime:** Java 21 + Maven (`mvn test`) • **Preview Mode:** Not required (unit-test assessment)\n\n# {title}\n\n{readme}"
    )
}

fn build_ai_interview_challenges(
    ai_dir: &Path,
    prepared_dir: &Path,
    source_repo_url: &str,
) -> Result<Vec<LoadedChallengePackage>, PracticeServiceError> {
    fs::create_dir_all(prepared_dir)
        .map_err(|e| PracticeServiceError::Storage(format!("failed creating prepared dir: {e}")))?;
    let mut dirs: Vec<PathBuf> = fs::read_dir(ai_dir)
        .map_err(|e| PracticeServiceError::Storage(format!("readdir AI_Interview failed: {e}")))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && p.file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|n| !n.starts_with('.'))
                && p.join("manage.py").is_file()
        })
        .collect();
    dirs.sort();

    let default_rules = "You are assisting a candidate on a timed Django backend debugging assessment.\n\
        - Read README.md for the client bug report, behavioural contract, and constraints.\n\
        - Keep edits clean and localized inside application modules.\n\
        - Do not edit test files (`*/tests.py` or `tests/test_*.py`) or `requirements.txt`.\n\
        - Verify fixes with `run_public_tests`.\n";

    let mut out = Vec::with_capacity(dirs.len());
    for ex_dir in dirs {
        let Some(folder) = ex_dir.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let slug = to_django_slug(folder);
        let dest = prepared_dir.join(&slug);
        if dest.exists() {
            let _ = fs::remove_dir_all(&dest);
        }
        copy_dir_all(&ex_dir, &dest)?;

        let raw_readme = fs::read_to_string(dest.join("README.md")).unwrap_or_default();
        let (parsed_title, summary) = parse_readme_title_and_summary(&slug, &raw_readme);
        let title = if parsed_title.to_ascii_lowercase().starts_with("django") {
            parsed_title.clone()
        } else {
            format!("Django: {parsed_title}")
        };
        let uses_pytest = dest.join("pytest.ini").is_file()
            || fs::read_to_string(dest.join("requirements.txt"))
                .map(|s| s.to_ascii_lowercase().contains("pytest"))
                .unwrap_or(false);
        let test_cmd = if uses_pytest {
            "pytest"
        } else {
            "python manage.py test"
        };
        let readme = format!(
            "> **Platform Runtime:** Python 3.12 + Django (`{test_cmd}`) • **Preview Mode:** Not required (backend tests)\n\n{raw_readme}"
        );
        fs::write(dest.join("README.md"), &readme).map_err(|e| {
            PracticeServiceError::Storage(format!("write {slug} README failed: {e}"))
        })?;
        if !dest.join("AI_ASSISTANT_RULES.md").exists() {
            fs::write(dest.join("AI_ASSISTANT_RULES.md"), default_rules).map_err(|e| {
                PracticeServiceError::Storage(format!("write {slug} rules failed: {e}"))
            })?;
        }

        let test_count = estimate_test_count(&dest, "Django");
        let solution_markdown = format!(
            "# Post-Submission Review Checklist — {parsed_title}\n\n\
             `{folder}` is an open-ended real-world backend debugging exercise from `Jessepelumi/AI_Interview` (upstream omits static answer keys).\n\n\
             Use **Generate AI Debrief** above to evaluate your actual code diff against the behavioural contract in `README.md`, and verify:\n\
             - Root cause fixed directly in the service/model/view layer rather than loosening tests.\n\
             - Regression / boundary cases (multi-tenant isolation, rounding, idempotency, or cache invalidation) covered cleanly.\n"
        );

        out.push(LoadedChallengePackage {
            descriptor: ChallengeDescriptor {
                slug,
                title,
                domain_summary: summary,
                stack: "Django".to_string(),
                test_count,
                duration_minutes: 60,
                source_repo: source_repo_url.to_string(),
                readme_markdown: readme,
                ai_rules_markdown: default_rules.to_string(),
                solution_markdown,
                control_plane_assessment_id: None,
                control_plane_version_id: None,
                repo_digest: String::new(),
                synced_at: Utc::now(),
            },
            zip_bytes: zip_directory(&dest)?,
        });
    }
    Ok(out)
}

fn to_django_slug(pascal: &str) -> String {
    let mut slug = String::from("django-");
    let chars: Vec<char> = pascal.chars().collect();
    for (idx, &ch) in chars.iter().enumerate() {
        if idx > 0
            && ch.is_ascii_uppercase()
            && (chars[idx - 1].is_ascii_lowercase()
                || (idx + 1 < chars.len() && chars[idx + 1].is_ascii_lowercase()))
        {
            slug.push('-');
        }
        slug.push(ch.to_ascii_lowercase());
    }
    slug
}

fn build_taskflow_challenge(
    repo_dir: &Path,
    prepared_dir: &Path,
    source_repo_url: &str,
) -> Result<Option<LoadedChallengePackage>, PracticeServiceError> {
    let backend_src = repo_dir.join("backend");
    if !backend_src.is_dir() || !backend_src.join("package.json").is_file() {
        return Ok(None);
    }
    fs::create_dir_all(prepared_dir)
        .map_err(|e| PracticeServiceError::Storage(format!("failed creating prepared dir: {e}")))?;

    let slug = "node-taskflow-mongo".to_string();
    let dest = prepared_dir.join(&slug);
    if dest.exists() {
        let _ = fs::remove_dir_all(&dest);
    }
    copy_dir_all(repo_dir, &dest)?;

    // Place clean root Node+Mongo entrypoint, package manifest, and Jest config while keeping backend/ and frontend/ paths faithful.
    let raw_pkg = fs::read_to_string(backend_src.join("package.json")).map_err(|e| {
        PracticeServiceError::Storage(format!("read taskflow backend/package.json failed: {e}"))
    })?;
    let mut pkg_val: serde_json::Value = serde_json::from_str(&raw_pkg).map_err(|e| {
        PracticeServiceError::Storage(format!("parse taskflow backend/package.json failed: {e}"))
    })?;
    if let Some(obj) = pkg_val.as_object_mut() {
        obj.remove("jest");
        obj.insert("name".to_string(), serde_json::json!("taskflow-workspace"));
        obj.insert(
            "name".to_string(),
            serde_json::json!("taskflow-workspace"),
        );
        obj.insert("main".to_string(), serde_json::json!("server.js"));
        obj.insert(
            "scripts".to_string(),
            serde_json::json!({
                "start": "node server.js",
                "test": "jest --runInBand --detectOpenHandles"
            }),
        );
    }
    let root_pkg = serde_json::to_string_pretty(&pkg_val).map_err(|e| {
        PracticeServiceError::Storage(format!("serialize taskflow package.json failed: {e}"))
    })?;
    fs::write(dest.join("package.json"), root_pkg).map_err(|e| {
        PracticeServiceError::Storage(format!("write taskflow root package.json failed: {e}"))
    })?;
    if backend_src.join("package-lock.json").is_file() {
        fs::copy(
            backend_src.join("package-lock.json"),
            dest.join("package-lock.json"),
        )
        .map_err(|e| {
            PracticeServiceError::Storage(format!("copy taskflow package-lock.json failed: {e}"))
        })?;
    }

    fs::write(
        dest.join("server.js"),
        "process.env.MONGO_URI = process.env.MONGO_URI || process.env.MONGODB_URI;\nrequire(\"./backend/server.js\");\n",
    )
    .map_err(|e| PracticeServiceError::Storage(format!("write taskflow server.js failed: {e}")))?;

    fs::write(
        dest.join("jest.config.js"),
        "const fs = require(\"node:fs\");\n\
         module.exports = {\n\
           testEnvironment: \"node\",\n\
           testTimeout: 30000,\n\
           ...(fs.existsSync(\"/opt/deps/node_modules\") ? { modulePaths: [\"/opt/deps/node_modules\"] } : {}),\n\
           testMatch: [\"<rootDir>/backend/tests/**/*.test.js\"],\n\
         };\n",
    )
    .map_err(|e| PracticeServiceError::Storage(format!("write taskflow jest.config.js failed: {e}")))?;

    // Replace placeholder interview .env so preview & tests never read MONGO_URI=get-during-interview.
    fs::write(
        dest.join("backend/.env"),
        "NODE_ENV=development\nJWT_SECRET=taskflow_local_jwt_secret_key\nJWT_EXPIRES_IN=7d\n",
    )
    .map_err(|e| {
        PracticeServiceError::Storage(format!("write taskflow backend/.env failed: {e}"))
    })?;

    let raw_readme = fs::read_to_string(dest.join("README.md")).unwrap_or_default();
    let (_, summary) = parse_readme_title_and_summary(&slug, &raw_readme);
    let readme = format!(
        "> **Platform Runtime:** Node.js 22 + Express + MongoMemoryServer (`jest`) • **Preview Mode:** Live API preview supported (`GET /api/health`)\n\n{raw_readme}"
    );
    fs::write(dest.join("README.md"), &readme)
        .map_err(|e| PracticeServiceError::Storage(format!("write taskflow README failed: {e}")))?;

    let rules = "You are assisting a candidate on a timed Node.js + Express + MongoDB debugging assessment (TaskFlow).\n\
        - Inspect `backend/controllers/taskController.js` and `backend/tests/task.test.js`.\n\
        - Preserve the API contract (`404` missing, `403` non-owner, `200` updated/deleted payload).\n\
        - Do not modify files under `backend/tests/`, `jest.config.js`, or `package.json`.\n\
        - Verify all 23 Jest tests with `run_public_tests`.\n";
    fs::write(dest.join("AI_ASSISTANT_RULES.md"), rules)
        .map_err(|e| PracticeServiceError::Storage(format!("write taskflow rules failed: {e}")))?;

    let solution_markdown = "# Official Solution Notes — TaskFlow (`backend/controllers/taskController.js`)\n\n\
        1. **`updateTask` (`PUT /api/tasks/:id`):**\n\
           - Fixed inverted guard `if (task)` -> `if (!task)`.\n\
           - Destructured `description` and `dueDate` alongside `title`, `status`, and `priority`.\n\
           - Changed `await updatedTask.save()` (TDZ `ReferenceError`) -> `await task.save()`.\n\
        2. **`deleteTask` (`DELETE /api/tasks/:id`):**\n\
           - Fixed lookup `Task.findById(req.params)` -> `Task.findById(req.params.id)`.\n\
           - Replaced deprecated/removed Mongoose 8 `await task.remove()` with `await task.deleteOne()`.\n";

    let test_count = estimate_test_count(&dest, "Node.js");
    Ok(Some(LoadedChallengePackage {
        descriptor: ChallengeDescriptor {
            slug,
            title: "TaskFlow Task Manager (Node + MongoDB)".to_string(),
            domain_summary: summary,
            stack: "Node.js".to_string(),
            test_count,
            duration_minutes: 45,
            source_repo: source_repo_url.to_string(),
            readme_markdown: readme,
            ai_rules_markdown: rules.to_string(),
            solution_markdown: solution_markdown.to_string(),
            control_plane_assessment_id: None,
            control_plane_version_id: None,
            repo_digest: String::new(),
            synced_at: Utc::now(),
        },
        zip_bytes: zip_directory(&dest)?,
    }))
}

fn build_bananagram_challenge(
    repo_dir: &Path,
    prepared_dir: &Path,
    source_repo_url: &str,
) -> Result<Option<LoadedChallengePackage>, PracticeServiceError> {
    let assessment_dir = repo_dir.join("pricing-bug-assessment");
    let fastapi_src = assessment_dir.join("backend-fastapi");
    if !fastapi_src.is_dir() || !fastapi_src.join("requirements.txt").is_file() {
        return Ok(None);
    }
    fs::create_dir_all(prepared_dir)
        .map_err(|e| PracticeServiceError::Storage(format!("failed creating prepared dir: {e}")))?;

    let slug = "python-bananagram-pricing".to_string();
    let dest = prepared_dir.join(&slug);
    if dest.exists() {
        let _ = fs::remove_dir_all(&dest);
    }
    copy_dir_all(&fastapi_src, &dest)?;

    // Include frontend pricing helper (without package.json) so candidate can compare UI calculation logic.
    let fe_helper = assessment_dir.join("frontend/src/helpers/calculatePrice.ts");
    if fe_helper.is_file() {
        let helper_dst = dest.join("frontend/src/helpers/calculatePrice.ts");
        if let Some(p) = helper_dst.parent() {
            let _ = fs::create_dir_all(p);
        }
        let _ = fs::copy(&fe_helper, &helper_dst);
    }

    // Add regression tests exposing the promo-vs-referral-credit ordering bug in app/services/pricing_service.py.
    let test_path = dest.join("tests/test_pricing_service.py");
    let mut test_src = fs::read_to_string(&test_path).map_err(|e| {
        PracticeServiceError::Storage(format!("read test_pricing_service.py failed: {e}"))
    })?;
    if !test_src.contains("test_applies_promo_code_before_referral_credit") {
        test_src.push_str(
            r#"

def test_applies_promo_code_before_referral_credit(db, customer_and_subscription):
    """Promo percentage applies to base price before subtracting fixed referral credit."""
    customer, subscription = customer_and_subscription
    customer.referral_credit_cents = 2000
    promo = PromoCode(code="SAVE10", discount_percentage=10, active=True)
    db.add(promo)
    db.flush()
    db.add(SubscriptionPromoCode(subscription_id=subscription.id, promo_code_id=promo.id))
    db.flush()

    result = calculate_price(subscription, db)
    assert result.total == 16000
    assert result.promo_discount_percentage == 10
    assert result.referral_credit_applied == 2000


def test_combined_promo_and_credit_floor_at_zero(db, customer_and_subscription):
    """Combined promo discount + referral credit must never drop total below zero."""
    customer, subscription = customer_and_subscription
    subscription.base_price_cents = 10000
    customer.referral_credit_cents = 6000
    promo = PromoCode(code="SAVE50", discount_percentage=50, active=True)
    db.add(promo)
    db.flush()
    db.add(SubscriptionPromoCode(subscription_id=subscription.id, promo_code_id=promo.id))
    db.flush()

    result = calculate_price(subscription, db)
    assert result.total == 0
"#,
        );
        fs::write(&test_path, &test_src).map_err(|e| {
            PracticeServiceError::Storage(format!("write test_pricing_service.py failed: {e}"))
        })?;
    }

    let raw_readme = fs::read_to_string(assessment_dir.join("README.md")).unwrap_or_default();
    let readme = format!(
        "# Bananagram — Subscription Pricing Bug (FastAPI + SQLAlchemy)\n\n\
         > **Platform Runtime:** Python 3.12 + FastAPI + SQLAlchemy (`pytest`) • **Preview Mode:** Not required (unit & service pytest suite)\n\n\
         ## Problem Report\n\n\
         Customers who have **both** an active percentage promo code (e.g. `GOBANANAS` 10% off) **and** a fixed referral credit are being overcharged at checkout compared with cached dashboard prices (`app/jobs/update_cached_price.py`) and frontend estimates (`frontend/src/helpers/calculatePrice.ts`).\n\n\
         ## Task\n\n\
         1. Run `pytest` (`Run Tests` or Terminal) to reproduce the pricing calculation failures.\n\
         2. Compare `app/services/pricing_service.py` with `app/jobs/update_cached_price.py` and `frontend/src/helpers/calculatePrice.ts`.\n\
         3. Fix `calculate_price` in `app/services/pricing_service.py` without modifying `tests/test_pricing_service.py`.\n\n\
         ---\n\n\
         {raw_readme}"
    );
    fs::write(dest.join("README.md"), &readme).map_err(|e| {
        PracticeServiceError::Storage(format!("write bananagram README failed: {e}"))
    })?;

    let rules = "You are assisting a candidate on a timed FastAPI subscription pricing debugging assessment.\n\
        - Inspect `app/services/pricing_service.py`, `app/jobs/update_cached_price.py`, and `frontend/src/helpers/calculatePrice.ts`.\n\
        - Do not edit files under `tests/` or `requirements.txt`.\n\
        - Verify all pytest cases pass with `run_public_tests`.\n";
    fs::write(dest.join("AI_ASSISTANT_RULES.md"), rules).map_err(|e| {
        PracticeServiceError::Storage(format!("write bananagram rules failed: {e}"))
    })?;

    let solution_markdown = "# Official Solution Notes — Bananagram (`app/services/pricing_service.py`)\n\n\
        - **Root cause:** `calculate_price` in `app/services/pricing_service.py` subtracted `customer.referral_credit_cents` **before** applying `promo.discount_percentage`, causing combined discounts to yield `(base - credit) * (1 - pct)` instead of `round(base * (1 - pct)) - credit`.\n\
        - **Fix:** Apply active promo code percentages first (`price = round(price * (1 - promo_pct / 100.0))`), then subtract `customer.referral_credit_cents` and clamp with `max(price, 0)`, matching `app/jobs/update_cached_price.py` and `frontend/src/helpers/calculatePrice.ts`.\n";

    let test_count = estimate_test_count(&dest, "Python");
    Ok(Some(LoadedChallengePackage {
        descriptor: ChallengeDescriptor {
            slug,
            title: "Bananagram: Subscription Pricing Bug (FastAPI)".to_string(),
            domain_summary: "Fix promo-percentage vs referral-credit ordering discrepancy in FastAPI `calculate_price` matching background job & frontend helpers (7 pytest cases).".to_string(),
            stack: "Python".to_string(),
            test_count,
            duration_minutes: 40,
            source_repo: source_repo_url.to_string(),
            readme_markdown: readme,
            ai_rules_markdown: rules.to_string(),
            solution_markdown: solution_markdown.to_string(),
            control_plane_assessment_id: None,
            control_plane_version_id: None,
            repo_digest: String::new(),
            synced_at: Utc::now(),
        },
        zip_bytes: zip_directory(&dest)?,
    }))
}

fn extract_karat_tasks_for_drills(tasks_md: &str, drills: &[&str]) -> String {
    if tasks_md.trim().is_empty() {
        return String::new();
    }
    let mut sections = Vec::new();
    let mut keep = false;
    let mut cur = String::new();
    for line in tasks_md.lines() {
        if line.starts_with("## ") {
            if keep && !cur.trim().is_empty() {
                sections.push(cur.trim().to_string());
            }
            cur.clear();
            let lower = line.to_ascii_lowercase();
            keep = drills
                .iter()
                .any(|d| lower.contains(&format!("`{d}`")) || lower.contains(d));
        }
        if keep {
            cur.push_str(line);
            cur.push('\n');
        }
    }
    if keep && !cur.trim().is_empty() {
        sections.push(cur.trim().to_string());
    }
    if sections.is_empty() {
        String::new()
    } else {
        format!("## Specifications\n\n{}", sections.join("\n\n"))
    }
}

fn git_show_file(repo_dir: &Path, rev_path: &str) -> String {
    Command::new("git")
        .args(["-C", &repo_dir.to_string_lossy(), "show", rev_path])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

fn extract_git_branch_solution(repo_dir: &Path, branch: &str, path_prefix: &str) -> String {
    let out = Command::new("git")
        .args([
            "-C",
            &repo_dir.to_string_lossy(),
            "diff",
            &format!("HEAD..{branch}"),
            "--",
            path_prefix,
        ])
        .output();
    match out {
        Ok(o) if o.status.success() => {
            let diff = String::from_utf8_lossy(&o.stdout);
            if diff.trim().is_empty() {
                String::new()
            } else {
                format!(
                    "```diff\n{}\n```",
                    diff.chars().take(12_000).collect::<String>()
                )
            }
        }
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        build_bananagram_challenge, build_taskflow_challenge, detect_stack, estimate_test_count,
        strip_disabled_annotations, to_django_slug,
    };
    use std::fs;
    use uuid::Uuid;

    #[test]
    fn strips_disabled_annotations_and_distinguishes_plain_java21_from_spring() {
        let src = "@Disabled(\"part 1\")\nclass FooTest {\n    @Test\n    void ok() {}\n    @Disabled(\"part 2\")\n    @Test\n    void p2() {}\n}\n";
        let out = strip_disabled_annotations(src);
        assert!(!out.contains("@Disabled"));
        assert_eq!(out.matches("@Test").count(), 2);

        let root = std::env::temp_dir().join(format!("stack-detect-{}", Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("pom.xml"),
            "<project><properties><maven.compiler.release>21</maven.compiler.release></properties></project>",
        )
        .unwrap();
        assert_eq!(detect_stack(&root), "Java 21");
        fs::write(
            root.join("pom.xml"),
            "<project><dependencies><dependency><artifactId>spring-boot-starter-web</artifactId></dependency></dependencies></project>",
        )
        .unwrap();
        assert_eq!(detect_stack(&root), "Spring Boot");

        assert_eq!(to_django_slug("CheckoutQuotes"), "django-checkout-quotes");
        assert_eq!(to_django_slug("NorthstarFX"), "django-northstar-fx");
        assert_eq!(to_django_slug("Skylark"), "django-skylark");
        fs::create_dir_all(root.join("quotes")).unwrap();
        fs::write(root.join("manage.py"), "# django\n").unwrap();
        fs::write(
            root.join("quotes/tests.py"),
            "def test_a():\n    pass\ndef test_b():\n    pass\n",
        )
        .unwrap();
        assert_eq!(estimate_test_count(&root, "Django"), 2);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn taskflow_hoists_single_jest_config_and_bananagram_appends_indented_pytest_cases() {
        let root = std::env::temp_dir().join(format!("challenge-build-{}", Uuid::new_v4()));
        let prepared = root.join("prepared");

        // TaskFlow fixture with embedded "jest" block in backend/package.json
        let tf_repo = root.join("taskflow-repo");
        fs::create_dir_all(tf_repo.join("backend/tests")).unwrap();
        fs::write(
            tf_repo.join("backend/package.json"),
            r#"{"name":"taskflow","scripts":{"test":"jest"},"jest":{"testEnvironment":"node"}}"#,
        )
        .unwrap();
        fs::write(
            tf_repo.join("backend/tests/task.test.js"),
            "test('ok', () => {});\n",
        )
        .unwrap();
        let tf_pkg = build_taskflow_challenge(&tf_repo, &prepared, "https://example.com/tf")
            .unwrap()
            .expect("taskflow package");
        assert_eq!(tf_pkg.descriptor.slug, "node-taskflow-mongo");
        let root_pkg: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(prepared.join("node-taskflow-mongo/package.json")).unwrap(),
        )
        .unwrap();
        assert!(root_pkg.get("jest").is_none());
        assert!(
            prepared
                .join("node-taskflow-mongo/jest.config.js")
                .is_file()
        );

        // Bananagram fixture
        let bg_repo = root.join("bananagram-repo");
        let fastapi = bg_repo.join("pricing-bug-assessment/backend-fastapi");
        fs::create_dir_all(fastapi.join("tests")).unwrap();
        fs::write(fastapi.join("requirements.txt"), "pytest\n").unwrap();
        fs::write(
            fastapi.join("tests/test_pricing_service.py"),
            "def test_existing():\n    assert True\n",
        )
        .unwrap();
        let bg_pkg = build_bananagram_challenge(&bg_repo, &prepared, "https://example.com/bg")
            .unwrap()
            .expect("bananagram package");
        assert_eq!(bg_pkg.descriptor.slug, "python-bananagram-pricing");
        assert_eq!(bg_pkg.descriptor.test_count, 3);
        let written_py = fs::read_to_string(
            prepared.join("python-bananagram-pricing/tests/test_pricing_service.py"),
        )
        .unwrap();
        assert!(written_py.contains("\n    result = calculate_price(subscription, db)\n"));
        assert!(written_py.contains("\n    assert result.total == 16000\n"));

        let _ = fs::remove_dir_all(&root);
    }
}
