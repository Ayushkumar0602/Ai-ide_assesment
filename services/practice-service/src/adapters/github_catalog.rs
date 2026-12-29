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

pub struct GitHubPracticeCatalogAdapter {
    challenges_repo_url: String,
    solutions_repo_url: String,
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
        Self {
            challenges_repo_url,
            solutions_repo_url,
            cache_root,
        }
    }

    fn challenges_dir(&self) -> PathBuf {
        self.cache_root.join("challenges")
    }

    fn solutions_dir(&self) -> PathBuf {
        self.cache_root.join("solutions")
    }

    fn ensure_cloned_blocking(&self) -> Result<(), PracticeServiceError> {
        fs::create_dir_all(&self.cache_root).map_err(|e| {
            PracticeServiceError::Storage(format!("failed creating practice cache dir: {e}"))
        })?;
        sync_git_repo(&self.challenges_repo_url, &self.challenges_dir())?;
        sync_git_repo(&self.solutions_repo_url, &self.solutions_dir())?;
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

            let mut out = Vec::with_capacity(entries.len());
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
            Ok(out)
        })
        .await
        .map_err(|e| PracticeServiceError::Storage(format!("catalog worker failed: {e}")))?
    }

    async fn package_challenge_zip(&self, slug: &str) -> Result<Vec<u8>, PracticeServiceError> {
        let dir = self.challenges_dir().join(slug);
        if !dir.is_dir() {
            let challenges_url = self.challenges_repo_url.clone();
            let solutions_url = self.solutions_repo_url.clone();
            let cache_root = self.cache_root.clone();
            let cdir = self.challenges_dir();
            let sdir = self.solutions_dir();
            let slug_owned = slug.to_string();
            return tokio::task::spawn_blocking(move || {
                fs::create_dir_all(&cache_root).map_err(|e| {
                    PracticeServiceError::Storage(format!("failed creating practice cache: {e}"))
                })?;
                sync_git_repo(&challenges_url, &cdir)?;
                sync_git_repo(&solutions_url, &sdir)?;
                let target = cdir.join(&slug_owned);
                if !target.is_dir() {
                    return Err(PracticeServiceError::Upstream(format!(
                        "challenge directory '{slug_owned}' not found in repository"
                    )));
                }
                zip_directory(&target)
            })
            .await
            .map_err(|e| PracticeServiceError::Storage(format!("zip task failed: {e}")))?;
        }

        let _ = self.ensure_cloned_blocking();
        tokio::task::spawn_blocking(move || zip_directory(&dir))
            .await
            .map_err(|e| PracticeServiceError::Storage(format!("zip worker failed: {e}")))?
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
        "Spring Boot".to_string()
    } else if dir.join("test.sh").exists() {
        "C++".to_string()
    } else if dir.join("requirements.txt").exists() || dir.join("pytest.ini").exists() {
        "Django".to_string()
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
                "Django" if name.starts_with("test") && name.ends_with(".py") => {
                    count += u32::try_from(text.matches("def test_").count()).unwrap_or(0);
                }
                "Spring Boot" if name.ends_with(".java") && name.contains("Test") => {
                    count += u32::try_from(text.matches("@Test").count()).unwrap_or(0);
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
    count.max(6)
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
            ".git" | "node_modules" | "target" | "__pycache__" | ".pytest_cache" | ".DS_Store"
        ) {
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
