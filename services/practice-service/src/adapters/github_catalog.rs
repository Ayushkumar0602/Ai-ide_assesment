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
pub const DEFAULT_ILLEGAL_PROLLY_REPO_URL: &str = "https://github.com/AmanBanik/Illegal_prolly.git";
pub const DEFAULT_BUGBASH_REPO_URL: &str = "https://github.com/technoadnan/project.git";

pub struct GitHubPracticeCatalogAdapter {
    challenges_repo_url: String,
    solutions_repo_url: String,
    interview_prep_repo_url: String,
    ai_interview_repo_url: String,
    taskflow_repo_url: String,
    bananagram_repo_url: String,
    illegal_prolly_repo_url: String,
    bugbash_repo_url: String,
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
        let illegal_prolly_repo_url = std::env::var("PRACTICE_ILLEGAL_PROLLY_REPO")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_ILLEGAL_PROLLY_REPO_URL.to_string());
        let bugbash_repo_url = std::env::var("PRACTICE_BUGBASH_REPO")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_BUGBASH_REPO_URL.to_string());
        Self {
            challenges_repo_url,
            solutions_repo_url,
            interview_prep_repo_url,
            ai_interview_repo_url,
            taskflow_repo_url,
            bananagram_repo_url,
            illegal_prolly_repo_url,
            bugbash_repo_url,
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

    fn illegal_prolly_dir(&self) -> PathBuf {
        self.cache_root.join("illegal-prolly")
    }

    fn bugbash_dir(&self) -> PathBuf {
        self.cache_root.join("bug-bash-project")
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
        if let Err(err) = sync_git_repo(&self.illegal_prolly_repo_url, &self.illegal_prolly_dir()) {
            tracing::warn!(error = %err, "failed syncing Illegal_prolly repo; keeping existing cache");
        }
        if let Err(err) =
            sync_sparse_git_repo(&self.bugbash_repo_url, &self.bugbash_dir(), "bug-bash")
        {
            tracing::warn!(error = %err, "failed syncing Bug-Bash repo; keeping existing cache");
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
        let illegal_prolly_url = self.illegal_prolly_repo_url.clone();
        let illegal_prolly_dir = self.illegal_prolly_dir();
        let bugbash_url = self.bugbash_repo_url.clone();
        let bugbash_dir = self.bugbash_dir();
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

            if let Err(err) = sync_git_repo(&illegal_prolly_url, &illegal_prolly_dir) {
                tracing::warn!(error = %err, "skipping Illegal_prolly sync failure");
            }
            if illegal_prolly_dir.is_dir() {
                out.extend(build_illegal_prolly_challenges(
                    &illegal_prolly_dir,
                    &prepared_dir,
                    &illegal_prolly_url,
                )?);
            }

            if let Err(err) = sync_sparse_git_repo(&bugbash_url, &bugbash_dir, "bug-bash") {
                tracing::warn!(error = %err, "skipping Bug-Bash sync failure");
            }
            if bugbash_dir.join("bug-bash/exercises").is_dir() {
                out.extend(build_bugbash_exercises(
                    &bugbash_dir,
                    &prepared_dir,
                    &bugbash_url,
                )?);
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
        let illegal_prolly_url = self.illegal_prolly_repo_url.clone();
        let bugbash_url = self.bugbash_repo_url.clone();
        let cache_root = self.cache_root.clone();
        let cdir = self.challenges_dir();
        let sdir = self.solutions_dir();
        let idir = self.interview_prep_dir();
        let aidir = self.ai_interview_dir();
        let tdir = self.taskflow_dir();
        let bdir = self.bananagram_dir();
        let ipdir = self.illegal_prolly_dir();
        let bbdir = self.bugbash_dir();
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
            if let Err(err) = sync_git_repo(&illegal_prolly_url, &ipdir) {
                tracing::warn!(error = %err, "Illegal_prolly sync failed during zip lookup");
            }
            if ipdir.is_dir() {
                let _ = build_illegal_prolly_challenges(&ipdir, &pdir, &illegal_prolly_url)?;
            }
            if let Err(err) = sync_sparse_git_repo(&bugbash_url, &bbdir, "bug-bash") {
                tracing::warn!(error = %err, "Bug-Bash sync failed during zip lookup");
            }
            if bbdir.join("bug-bash/exercises").is_dir() {
                let _ = build_bugbash_exercises(&bbdir, &pdir, &bugbash_url)?;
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

fn sync_sparse_git_repo(
    repo_url: &str,
    dest: &Path,
    subdir: &str,
) -> Result<(), PracticeServiceError> {
    if dest.join(".git").exists() {
        let fetch = Command::new("git")
            .args(["-C", &dest.to_string_lossy(), "pull", "--ff-only"])
            .output();
        if let Ok(out) = fetch
            && out.status.success()
        {
            return Ok(());
        }
        return Ok(());
    }
    if dest.exists() {
        let _ = fs::remove_dir_all(dest);
    }
    let out = Command::new("git")
        .args([
            "clone",
            "--depth",
            "1",
            "--filter=blob:none",
            "--sparse",
            repo_url,
            &dest.to_string_lossy(),
        ])
        .output()
        .map_err(|e| PracticeServiceError::Upstream(format!("git sparse clone failed: {e}")))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(PracticeServiceError::Upstream(format!(
            "git sparse clone '{repo_url}' failed: {stderr}"
        )));
    }
    let sp = Command::new("git")
        .args([
            "-C",
            &dest.to_string_lossy(),
            "sparse-checkout",
            "set",
            subdir,
        ])
        .output()
        .map_err(|e| PracticeServiceError::Upstream(format!("sparse-checkout failed: {e}")))?;
    if !sp.status.success() {
        let stderr = String::from_utf8_lossy(&sp.stderr);
        return Err(PracticeServiceError::Upstream(format!(
            "sparse-checkout '{subdir}' failed: {stderr}"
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
            if matches!(
                name,
                ".git" | "node_modules" | "target" | "__pycache__" | "hidden"
            ) {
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
        obj.insert("name".to_string(), serde_json::json!("taskflow-workspace"));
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

struct ProllyExerciseSpec {
    folder: &'static str,
    slug: &'static str,
    title: &'static str,
    domain_summary: &'static str,
    duration_minutes: u32,
    has_flask_app: bool,
    bug_file: &'static str,
    original_code: &'static str,
    buggy_code: &'static str,
    solution_notes: &'static str,
}

const ILLEGAL_PROLLY_EXERCISES: &[ProllyExerciseSpec] = &[
    ProllyExerciseSpec {
        folder: "Proj_01",
        slug: "python-prolly-01-rate-limiter",
        title: "Rate Limiter (Sliding Window & Token Bucket)",
        domain_summary: "Fix sliding-window expiration boundary bug in multi-tenant thread-safe rate limiter (12 pytest cases).",
        duration_minutes: 45,
        has_flask_app: false,
        bug_file: "src/strategies/sliding_window.py",
        original_code: "while self._requests and self._requests[0][0] <= boundary:",
        buggy_code: "while self._requests and self._requests[0][0] < boundary:",
        solution_notes: "Evict requests strictly at or before the sliding window boundary (`self._requests[0][0] <= boundary`) so tokens consumed at exact boundary `now - window_seconds` expire cleanly.",
    },
    ProllyExerciseSpec {
        folder: "Proj_02",
        slug: "python-prolly-02-comments-replies",
        title: "Comments & Replies Hierarchy API (Flask)",
        domain_summary: "Fix snapshot mutation leak in Flask 2-level Comments & Replies discussion service (30 pytest cases, live preview).",
        duration_minutes: 45,
        has_flask_app: true,
        bug_file: "src/service.py",
        original_code: "return copy.deepcopy(reply)",
        buggy_code: "return reply",
        solution_notes: "Return `copy.deepcopy(reply)` from `add_reply` so external caller mutations do not mutate internal discussion state.",
    },
    ProllyExerciseSpec {
        folder: "Proj_03",
        slug: "python-prolly-03-url-shortener",
        title: "URL Shortener Service (Flask + SQLite)",
        domain_summary: "Fix TTL expiration enforcement in Flask + SQLite URL shortener service (21 pytest cases, live preview).",
        duration_minutes: 45,
        has_flask_app: true,
        bug_file: "src/service.py",
        original_code: "        if record.is_expired(now):\n            raise LinkExpiredError(f\"Short code '{short_code}' has expired\")",
        buggy_code: "        if False and record.is_expired(now):\n            raise LinkExpiredError(f\"Short code '{short_code}' has expired\")",
        solution_notes: "Restore `if record.is_expired(now):` in `UrlShortenerService.get_destination_and_record_hit` so expired links raise `LinkExpiredError` instead of redirecting.",
    },
    ProllyExerciseSpec {
        folder: "Proj_04",
        slug: "python-prolly-04-reservation-incident",
        title: "Reservation Service Incident (Flask + SQLite)",
        domain_summary: "Prevent over-capacity restoration bug during reservation cancellations in Flask + SQLite SlotWise (31 pytest cases, live preview).",
        duration_minutes: 60,
        has_flask_app: true,
        bug_file: "src/repository.py",
        original_code: "SET remaining_capacity = MIN(total_capacity, remaining_capacity + 1)",
        buggy_code: "SET remaining_capacity = remaining_capacity + 1",
        solution_notes: "Cap restored session seats at `total_capacity` (`MIN(total_capacity, remaining_capacity + 1)`) during reservation cancellation.",
    },
    ProllyExerciseSpec {
        folder: "Proj_06",
        slug: "python-prolly-06-feature-flags",
        title: "Feature Flag & Experiments Service (Flask)",
        domain_summary: "Fix rollout bucket boundary condition in Flask feature flag & targeting engine (34 pytest cases, live preview).",
        duration_minutes: 50,
        has_flask_app: true,
        bug_file: "src/evaluator.py",
        original_code: "        if bucket < cumulative:",
        buggy_code: "        if bucket <= cumulative:",
        solution_notes: "Use half-open rollout intervals (`if bucket < cumulative:`) because buckets span `[0.0, 100.0)` and `bucket == 0.0` at 0% must not match.",
    },
    ProllyExerciseSpec {
        folder: "Proj_07",
        slug: "python-prolly-07-image-pipeline",
        title: "Image Transform Pipeline (Memory Budget)",
        domain_summary: "Fix concurrent memory-budget race (`if` vs `while` re-check on condition wait) in image pipeline (17 pytest cases).",
        duration_minutes: 50,
        has_flask_app: false,
        bug_file: "src/memory_manager.py",
        original_code: "            while self._current_memory_bytes + size_bytes > self._max_memory_bytes:",
        buggy_code: "            if self._current_memory_bytes + size_bytes > self._max_memory_bytes:",
        solution_notes: "Always re-check memory capacity in a `while` loop after `self._condition.wait(...)` to avoid spurious wakeups and thundering-herd over-allocation.",
    },
    ProllyExerciseSpec {
        folder: "Proj_09",
        slug: "python-prolly-09-return-risk",
        title: "Return Risk Assessment Engine",
        domain_summary: "Reject boolean values mistakenly treated as ints in risk evaluation inputs (21 pytest cases).",
        duration_minutes: 45,
        has_flask_app: false,
        bug_file: "src/scorer.py",
        original_code: "        if isinstance(purchase_value, bool):\n            raise InvalidPurchaseValueError(\"purchase_value cannot be a boolean value\")",
        buggy_code: "        if False and isinstance(purchase_value, bool):\n            raise InvalidPurchaseValueError(\"purchase_value cannot be a boolean value\")",
        solution_notes: "Check `isinstance(purchase_value, bool)` before `isinstance(purchase_value, (int, float))` since `bool` subclasses `int` in Python.",
    },
    ProllyExerciseSpec {
        folder: "Proj_10",
        slug: "python-prolly-10-comment-moderation",
        title: "Comment Moderation & Strike Service",
        domain_summary: "Fix off-by-one auto-block strike threshold in comment moderation workflow (28 pytest cases).",
        duration_minutes: 50,
        has_flask_app: false,
        bug_file: "src/service.py",
        original_code: "                # Accumulate strike\n                user.strikes += 1\n                if user.strikes >= self._max_strikes:",
        buggy_code: "                # Accumulate strike\n                user.strikes += 1\n                if user.strikes > self._max_strikes:",
        solution_notes: "Block users once `user.strikes >= self._max_strikes` rather than strictly greater (`>`), matching the configured `max_strikes` policy.",
    },
    ProllyExerciseSpec {
        folder: "Proj_11",
        slug: "python-prolly-11-retry-safe-issues",
        title: "IssueHub: Retry-Safe Issue Service (Flask + OCC)",
        domain_summary: "Increment optimistic-locking version number on issue updates in Flask IssueHub service (28 pytest cases, live preview).",
        duration_minutes: 60,
        has_flask_app: true,
        bug_file: "src/service.py",
        original_code: "                version=current.version + 1,\n                created_at=current.created_at,",
        buggy_code: "                version=current.version,\n                created_at=current.created_at,",
        solution_notes: "Increment `version=current.version + 1` in `IssueService.update_issue` so stale concurrent writers receive `VersionConflictError`.",
    },
    ProllyExerciseSpec {
        folder: "Proj_14",
        slug: "python-prolly-14-private-watchlists",
        title: "ScreenShelf: Private Watchlists API (Flask + SQLite)",
        domain_summary: "Persist `delete_watchlist` transactions in Flask + SQLite ScreenShelf repository (23 pytest cases, live preview).",
        duration_minutes: 45,
        has_flask_app: true,
        bug_file: "src/repository.py",
        original_code: "            deleted = cursor.rowcount > 0\n            self._conn.commit()",
        buggy_code: "            deleted = cursor.rowcount > 0",
        solution_notes: "Call `self._conn.commit()` in `WatchlistRepository.delete_watchlist` so deletions persist cleanly across separate repository instances.",
    },
    ProllyExerciseSpec {
        folder: "Proj_15",
        slug: "python-prolly-15-password-reset",
        title: "Password Reset Workflow (Security & Time Windows)",
        domain_summary: "Enforce atomic single-use reset-code consumption to prevent replay attacks (21 pytest cases).",
        duration_minutes: 45,
        has_flask_app: false,
        bug_file: "src/service.py",
        original_code: "        # Atomically consume the code (single-use)\n        consumed = self._storage.mark_code_used(user.user_id, code.strip())\n        if not consumed:",
        buggy_code: "        # Replay-vulnerable code handling\n        consumed = True\n        if not consumed:",
        solution_notes: "Call `self._storage.mark_code_used(user.user_id, code.strip())` and reject reuse when `consumed` is `False`.",
    },
];

fn remove_binary_media_assets(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            remove_binary_media_assets(&p);
        } else if let Some(ext) = p.extension().and_then(|e| e.to_str())
            && matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "gif" | "mp4" | "webp"
            )
        {
            let _ = fs::remove_file(p);
        }
    }
}

fn build_illegal_prolly_challenges(
    repo_dir: &Path,
    prepared_dir: &Path,
    source_repo_url: &str,
) -> Result<Vec<LoadedChallengePackage>, PracticeServiceError> {
    fs::create_dir_all(prepared_dir)
        .map_err(|e| PracticeServiceError::Storage(format!("failed creating prepared dir: {e}")))?;
    let mut out = Vec::with_capacity(ILLEGAL_PROLLY_EXERCISES.len());

    for spec in ILLEGAL_PROLLY_EXERCISES {
        let proj_src = repo_dir.join(spec.folder);
        let has_complete_code = proj_src.join("src").is_dir() && proj_src.join("tests").is_dir();
        if !has_complete_code {
            continue;
        }
        let slug = spec.slug.to_string();
        let dest = prepared_dir.join(&slug);
        if dest.exists() {
            let _ = fs::remove_dir_all(&dest);
        }
        let proj_dest = dest.join(spec.folder);
        copy_dir_all(&proj_src, &proj_dest)?;
        remove_binary_media_assets(&proj_dest);

        // Inject deterministic starter bug so exercise starts as a real bug-fix problem.
        let target_path = proj_dest.join(spec.bug_file);
        if let Ok(src_text) = fs::read_to_string(&target_path)
            && src_text.contains(spec.original_code)
        {
            let buggy_text = src_text.replacen(spec.original_code, spec.buggy_code, 1);
            fs::write(&target_path, buggy_text).map_err(|e| {
                PracticeServiceError::Storage(format!("failed writing starter bug for {slug}: {e}"))
            })?;
        }

        fs::write(
            dest.join("pytest.ini"),
            format!(
                "[pytest]\npythonpath = .\ntestpaths = {}/tests\n",
                spec.folder
            ),
        )
        .map_err(|e| PracticeServiceError::Storage(format!("write pytest.ini for {slug}: {e}")))?;

        let req_src = repo_dir.join("requirements.txt");
        if req_src.is_file() {
            fs::copy(&req_src, dest.join("requirements.txt")).map_err(|e| {
                PracticeServiceError::Storage(format!("copy requirements.txt for {slug}: {e}"))
            })?;
        } else {
            fs::write(
                dest.join("requirements.txt"),
                "pytest>=8.0.0\nflask>=3.0.0\n",
            )
            .map_err(|e| {
                PracticeServiceError::Storage(format!("write requirements.txt for {slug}: {e}"))
            })?;
        }

        if spec.has_flask_app && proj_dest.join("src/app.py").is_file() {
            let app_py = format!(
                "import os\n\
                 from flask import jsonify\n\
                 from {folder}.src.app import create_app\n\n\
                 app = create_app()\n\n\
                 if not any(rule.rule == \"/\" for rule in app.url_map.iter_rules()):\n\
                     @app.route(\"/\", methods=[\"GET\"])\n\
                     def _service_index():\n\
                         return jsonify({{\n\
                             \"service\": \"{folder}\",\n\
                             \"status\": \"ok\",\n\
                             \"routes\": sorted(\n\
                                 rule.rule for rule in app.url_map.iter_rules() if not rule.rule.startswith(\"/static\")\n\
                             ),\n\
                         }}), 200\n\n\
                 if __name__ == \"__main__\":\n\
                     app.run(host=\"0.0.0.0\", port=int(os.environ.get(\"PORT\", \"5000\")), debug=False)\n",
                folder = spec.folder
            );
            fs::write(dest.join("app.py"), app_py).map_err(|e| {
                PracticeServiceError::Storage(format!("write app.py for {slug}: {e}"))
            })?;
        }

        let preview_note = if spec.has_flask_app {
            "Live HTTP Flask API preview supported (`app.py` -> `/api/...`)"
        } else {
            "Not required (pure Python systems / concurrency unit suite)"
        };
        let raw_readme = fs::read_to_string(proj_dest.join("README.md")).unwrap_or_default();
        let readme = format!(
            "# {title}\n\n\
             > **Platform Runtime:** Python 3.12 (`pytest`) • **Preview Mode:** {preview_note}\n\n\
             ## Task\n\n\
             1. Click **Run Tests** (or run `pytest` in Terminal) to inspect failing behavior.\n\
             2. Diagnose and fix `{folder}/{bug_file}` without modifying files under `{folder}/tests/`.\n\n\
             ---\n\n\
             {raw_readme}",
            title = spec.title,
            preview_note = preview_note,
            folder = spec.folder,
            bug_file = spec.bug_file,
        );
        fs::write(dest.join("README.md"), &readme).map_err(|e| {
            PracticeServiceError::Storage(format!("write README.md for {slug}: {e}"))
        })?;

        let rules = format!(
            "You are assisting a candidate on a timed Python debugging exercise ({title}).\n\
             - Inspect `{folder}/src/` and `{folder}/README.md`.\n\
             - Do not modify files under `{folder}/tests/`, `pytest.ini`, or `requirements.txt`.\n\
             - Verify all pytest cases pass with `run_public_tests`.\n",
            title = spec.title,
            folder = spec.folder,
        );
        fs::write(dest.join("AI_ASSISTANT_RULES.md"), &rules).map_err(|e| {
            PracticeServiceError::Storage(format!("write AI_ASSISTANT_RULES.md for {slug}: {e}"))
        })?;

        let solution_markdown = format!(
            "# Official Solution Notes — {title}\n\n\
             - **Target file:** `{folder}/{bug_file}`\n\
             - **Fix:** {notes}\n\n\
             ```python\n{orig}\n```\n",
            title = spec.title,
            folder = spec.folder,
            bug_file = spec.bug_file,
            notes = spec.solution_notes,
            orig = spec.original_code,
        );

        let test_count = estimate_test_count(&dest, "Python");
        out.push(LoadedChallengePackage {
            descriptor: ChallengeDescriptor {
                slug,
                title: spec.title.to_string(),
                domain_summary: spec.domain_summary.to_string(),
                stack: "Python".to_string(),
                test_count,
                duration_minutes: spec.duration_minutes,
                source_repo: source_repo_url.to_string(),
                readme_markdown: readme,
                ai_rules_markdown: rules,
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

fn build_bugbash_exercises(
    repo_dir: &Path,
    prepared_dir: &Path,
    source_repo_url: &str,
) -> Result<Vec<LoadedChallengePackage>, PracticeServiceError> {
    let exercises_dir = repo_dir.join("bug-bash/exercises");
    if !exercises_dir.is_dir() {
        return Ok(Vec::new());
    }
    fs::create_dir_all(prepared_dir)
        .map_err(|e| PracticeServiceError::Storage(format!("failed creating prepared dir: {e}")))?;

    let mut ex_dirs: Vec<PathBuf> = fs::read_dir(&exercises_dir)
        .map_err(|e| PracticeServiceError::Storage(format!("readdir bug-bash failed: {e}")))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.join("exercise.json").is_file() && p.join("tests").is_dir())
        .collect();
    ex_dirs.sort();

    let mut out = Vec::with_capacity(ex_dirs.len());
    for ex_dir in ex_dirs {
        let Some(folder) = ex_dir.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let meta_raw = fs::read_to_string(ex_dir.join("exercise.json")).unwrap_or_default();
        let meta: serde_json::Value = serde_json::from_str(&meta_raw).map_err(|e| {
            PracticeServiceError::Storage(format!("parse {folder}/exercise.json failed: {e}"))
        })?;

        let slug = format!("python-bugbash-{folder}");
        let dest = prepared_dir.join(&slug);
        if dest.exists() {
            let _ = fs::remove_dir_all(&dest);
        }
        copy_dir_all(&ex_dir, &dest)?;
        remove_binary_media_assets(&dest);

        // Strip spoiler & agent files so candidates and workspace AI cannot view embedded fixes or quiz answers.
        for spoiler in ["exercise.json", "agent.py"] {
            let sp = dest.join(spoiler);
            if sp.is_file() {
                let _ = fs::remove_file(sp);
            }
        }

        fs::write(
            dest.join("pytest.ini"),
            "[pytest]\npythonpath = .\ntestpaths = tests\n",
        )
        .map_err(|e| PracticeServiceError::Storage(format!("write pytest.ini for {slug}: {e}")))?;
        fs::write(dest.join("requirements.txt"), "pytest>=8.0.0\n").map_err(|e| {
            PracticeServiceError::Storage(format!("write requirements.txt for {slug}: {e}"))
        })?;

        let title = meta["title"].as_str().unwrap_or(folder).to_string();
        let raw_diff = meta["difficulty"].as_str().unwrap_or("medium");
        let diff_label = match raw_diff.to_ascii_lowercase().as_str() {
            "easy" => "Easy",
            "hard" => "Hard",
            _ => "Medium",
        };
        let minutes = meta["minutes"]
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(30);
        let summary = meta["summary"].as_str().unwrap_or("").to_string();
        let brief = meta["brief"].as_str().unwrap_or("").to_string();
        let spec_task = meta["spec"]["task"].as_str().unwrap_or("").to_string();
        let spec_rules = meta["spec"]["rules"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str())
                    .map(|s| format!("- {s}"))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();

        let public_count = estimate_test_count(&dest, "Python");
        let hidden_dir = dest.join("hidden");
        let hidden_count = if hidden_dir.is_dir() {
            estimate_test_count(&hidden_dir, "Python")
        } else {
            0
        };

        let mut readme = format!(
            "# {title}\n\n\
             > **Platform Runtime:** Python 3.12 (`pytest`) • **Difficulty:** {diff_label} • **Preview Mode:** Not required (CLI & Python module suite) • **Hidden Tests:** {hidden_count} hidden grading check(s) run on Submit\n\n\
             ## Overview\n\n\
             {summary}\n\n\
             {brief}\n\n"
        );
        if !spec_task.is_empty() || !spec_rules.is_empty() {
            readme.push_str("## Specification\n\n");
            if !spec_task.is_empty() {
                readme.push_str(&spec_task);
                readme.push_str("\n\n");
            }
            if !spec_rules.is_empty() {
                readme.push_str(&spec_rules);
                readme.push_str("\n\n");
            }
        }
        readme.push_str(&format!(
            "## Workflow\n\n\
             1. Click **Run Tests** (or run `pytest` in Terminal) to inspect the {public_count} public checks.\n\
             2. Optionally run `python main.py` in Terminal for an interactive CLI walkthrough.\n\
             3. Fix all failing behavior cleanly so both public tests and hidden edge-case grading pass on **Submit**.\n"
        ));
        fs::write(dest.join("README.md"), &readme)
            .map_err(|e| PracticeServiceError::Storage(format!("write README for {slug}: {e}")))?;

        let rules = format!(
            "You are assisting a candidate on a timed Python debugging exercise ({title}).\n\
             - Inspect the module files listed in `README.md` and run `run_public_tests`.\n\
             - Do not modify files under `tests/`, `conftest.py`, `pytest.ini`, or `requirements.txt`.\n\
             - Note: additional hidden grading tests run on final Submit, so verify edge cases carefully.\n"
        );
        fs::write(dest.join("AI_ASSISTANT_RULES.md"), &rules)
            .map_err(|e| PracticeServiceError::Storage(format!("write rules for {slug}: {e}")))?;

        let mut solution_md = format!("# Official Solution Notes — {title}\n\n");
        if let Some(bugs) = meta["bugs"].as_array() {
            for (idx, bug) in bugs.iter().enumerate() {
                let b_title = bug["title"].as_str().unwrap_or("Bug");
                let b_file = bug["file"].as_str().unwrap_or("");
                let b_explain = bug["explain"].as_str().unwrap_or("");
                solution_md.push_str(&format!(
                    "### {}. {} (`{}`)\n\n{}\n\n",
                    idx + 1,
                    b_title,
                    b_file,
                    b_explain
                ));
                if let Some(fixes) = bug["fix"].as_array() {
                    for fx in fixes {
                        let find = fx["find"].as_str().unwrap_or("");
                        let rep = fx["replace"].as_str().unwrap_or("");
                        if !find.is_empty() || !rep.is_empty() {
                            solution_md.push_str(&format!(
                                "```python\n# Replace:\n{find}\n\n# With:\n{rep}\n```\n\n"
                            ));
                        }
                    }
                }
            }
        }

        out.push(LoadedChallengePackage {
            descriptor: ChallengeDescriptor {
                slug,
                title,
                domain_summary: if hidden_count > 0 {
                    format!("{summary} ({public_count} public + {hidden_count} hidden tests)")
                } else {
                    summary
                },
                stack: "Python".to_string(),
                test_count: public_count,
                duration_minutes: minutes,
                source_repo: source_repo_url.to_string(),
                readme_markdown: readme,
                ai_rules_markdown: rules,
                solution_markdown: solution_md,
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
        build_bananagram_challenge, build_bugbash_exercises, build_illegal_prolly_challenges,
        build_taskflow_challenge, detect_stack, estimate_test_count, strip_disabled_annotations,
        to_django_slug,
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

        // Illegal_prolly fixture: skips queued Proj_05, generates app.py only for Flask projects
        let ip_repo = root.join("illegal-prolly-repo");
        fs::create_dir_all(&ip_repo).unwrap();
        fs::write(
            ip_repo.join("requirements.txt"),
            "pytest>=8.0.0\nflask>=3.0.0\n",
        )
        .unwrap();
        // Proj_05 queued (no src/ or tests/)
        fs::create_dir_all(ip_repo.join("Proj_05")).unwrap();
        // Proj_01 library (no Flask app.py)
        fs::create_dir_all(ip_repo.join("Proj_01/src/strategies")).unwrap();
        fs::create_dir_all(ip_repo.join("Proj_01/tests")).unwrap();
        fs::write(
            ip_repo.join("Proj_01/src/strategies/sliding_window.py"),
            "while self._requests and self._requests[0][0] <= boundary:\n    pass\n",
        )
        .unwrap();
        fs::write(
            ip_repo.join("Proj_01/tests/test_sw.py"),
            "def test_ok():\n    assert True\n",
        )
        .unwrap();
        // Proj_03 Flask web API (generates root app.py)
        fs::create_dir_all(ip_repo.join("Proj_03/src")).unwrap();
        fs::create_dir_all(ip_repo.join("Proj_03/tests")).unwrap();
        fs::write(
            ip_repo.join("Proj_03/src/app.py"),
            "def create_app():\n    return None\n",
        )
        .unwrap();
        fs::write(
            ip_repo.join("Proj_03/src/service.py"),
            "        if record.is_expired(now):\n            raise LinkExpiredError(f\"Short code '{short_code}' has expired\")\n",
        )
        .unwrap();
        fs::write(
            ip_repo.join("Proj_03/tests/test_url.py"),
            "def test_u1():\n    assert True\ndef test_u2():\n    assert True\n",
        )
        .unwrap();

        let ip_pkgs =
            build_illegal_prolly_challenges(&ip_repo, &prepared, "https://example.com/ip").unwrap();
        assert_eq!(ip_pkgs.len(), 2);
        assert!(
            !prepared
                .join("python-prolly-01-rate-limiter/app.py")
                .exists()
        );
        assert!(
            prepared
                .join("python-prolly-03-url-shortener/app.py")
                .is_file()
        );
        let p1_sw = fs::read_to_string(
            prepared.join("python-prolly-01-rate-limiter/Proj_01/src/strategies/sliding_window.py"),
        )
        .unwrap();
        assert!(p1_sw.contains("< boundary:"));

        // Bug-Bash fixture: strips exercise.json + agent.py, preserves hidden/test_hidden.py in zip, counts only public tests
        let bb_repo = root.join("bugbash-repo");
        let card_ex = bb_repo.join("bug-bash/exercises/card-game");
        fs::create_dir_all(card_ex.join("tests")).unwrap();
        fs::create_dir_all(card_ex.join("hidden")).unwrap();
        fs::write(
            card_ex.join("exercise.json"),
            r#"{"title":"Card Game","difficulty":"medium","minutes":30,"summary":"Fifteen game.","brief":"Brief","spec":{"task":"Task","rules":["Rule 1"]},"bugs":[{"title":"Rank","file":"cards.py","explain":"Use card[:-1].","fix":[{"find":"card[0]","replace":"card[:-1]"}]}]}"#,
        )
        .unwrap();
        fs::write(card_ex.join("agent.py"), "SECRET_RULES = []\n").unwrap();
        fs::write(card_ex.join("cards.py"), "def rank(c): return c[0]\n").unwrap();
        fs::write(
            card_ex.join("tests/test_fifteen.py"),
            "def test_a():\n    assert True\ndef test_b():\n    assert True\n",
        )
        .unwrap();
        fs::write(
            card_ex.join("hidden/test_hidden.py"),
            "def test_secret():\n    assert True\n",
        )
        .unwrap();

        let bb_pkgs =
            build_bugbash_exercises(&bb_repo, &prepared, "https://example.com/bb").unwrap();
        assert_eq!(bb_pkgs.len(), 1);
        assert_eq!(bb_pkgs[0].descriptor.slug, "python-bugbash-card-game");
        assert_eq!(bb_pkgs[0].descriptor.test_count, 2);
        assert!(
            bb_pkgs[0]
                .descriptor
                .solution_markdown
                .contains("Use card[:-1].")
        );
        assert!(
            !prepared
                .join("python-bugbash-card-game/exercise.json")
                .exists()
        );
        assert!(!prepared.join("python-bugbash-card-game/agent.py").exists());
        assert!(
            prepared
                .join("python-bugbash-card-game/hidden/test_hidden.py")
                .is_file()
        );

        let _ = fs::remove_dir_all(&root);
    }
}
