use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write};
use std::path::Path;

use semver::Version;
use serde::{Deserialize, Serialize};

use crate::{builds::Build, dependency, fit, registry::Registry, schema::*};
use sunrise_mod_package::index::v2::collection::Member;

/// How often each project and collection was downloaded, as `.github/registry-v2/downloads.py`
/// writes it. An id it leaves out gets no `downloads` in the index.
#[derive(Default, Deserialize)]
pub struct Downloads {
    #[serde(default)]
    projects: BTreeMap<String, u64>,
    #[serde(default)]
    collections: BTreeMap<String, CollectionCount>,
}

/// A collection's installs: its counter asset's download count, and the counter's address that
/// the launcher downloads once per collection install.
#[derive(Deserialize)]
struct CollectionCount {
    installs: u64,
    counter: String,
}

impl Downloads {
    pub fn read(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// The collection's count and counter, when the counter is this registry's
    /// `collection-installs` asset for exactly that collection.
    fn collection(&self, id: &str) -> Option<(u64, &str)> {
        let count = self.collections.get(id)?;
        let url = count.counter.as_str();
        let owned = url
            .strip_prefix("https://github.com/")
            .and_then(|rest| {
                rest.strip_suffix(&format!("/releases/download/collection-installs/{id}"))
            })
            .is_some_and(|repository| {
                repository.split('/').count() == 2
                    && repository
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
            });
        owned.then_some((count.installs, url))
    }
}

#[derive(Serialize)]
struct Index<'a> {
    schema: u8,
    serial: u64,
    generated: &'a str,
    builds: Vec<Build>,
    categories: &'a [Category],
    projects: Vec<IndexProject<'a>>,
    collections: Vec<IndexCollection<'a>>,
    revoked: &'a [Revocation],
}

#[derive(Serialize)]
struct IndexProject<'a> {
    id: &'a ProjectId,
    slug: &'a Slug,
    #[serde(rename = "mod")]
    mod_id: &'a ModId,
    kind: Kind,
    name: &'a Text,
    summary: &'a Text,
    description: &'a Text,
    authors: &'a [Text],
    owners: &'a [Login],
    license: &'a Text,
    homepage: Option<&'a Link>,
    issues: Option<&'a Link>,
    source: Option<&'a Link>,
    icon: String,
    screenshots: Vec<IndexScreenshot<'a>>,
    categories: &'a [Slug],
    repository: IndexRepository<'a>,
    workflow: &'a Text,
    releases: Vec<IndexRelease<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    downloads: Option<u64>,
}

#[derive(Serialize)]
struct IndexCollection<'a> {
    id: &'a ProjectId,
    name: &'a str,
    summary: &'a str,
    description: &'a str,
    publisher: &'a str,
    icon: String,
    members: Vec<&'a Member>,
    /// Installs of the collection itself, never its members' own downloads.
    #[serde(skip_serializing_if = "Option::is_none")]
    downloads: Option<u64>,
    /// What the launcher downloads once when a player installs the collection.
    #[serde(skip_serializing_if = "Option::is_none")]
    counter: Option<&'a str>,
}

#[derive(Serialize)]
struct IndexScreenshot<'a> {
    path: String,
    caption: &'a str,
}

#[derive(Serialize)]
struct IndexRepository<'a> {
    id: RepositoryId,
    name: &'a RepositoryName,
    path: &'a PackagePath,
}

#[derive(Serialize)]
struct IndexRelease<'a> {
    version: &'a Version,
    published: &'a str,
    sunrise: &'a BuildName,
    workflow: &'a SignerWorkflowRef,
    repository: RepositoryId,
    fits: Vec<&'a BuildName>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    does_not_fit: Vec<&'a BuildName>,
    file: &'a Asset,
    dependencies: &'a [Dependency],
    #[serde(skip_serializing_if = "<[JarRef]>::is_empty")]
    jars: &'a [JarRef],
    #[serde(skip_serializing_if = "Vec::is_empty")]
    dependency_unavailable: Vec<DependencyUnavailable<'a>>,
    /// The release's original jars that Modrinth no longer lists.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    jar_unavailable: Vec<&'a JarRef>,
}

/// A build the release fits on which nothing listed can satisfy its required dependency `mod`.
#[derive(Serialize)]
struct DependencyUnavailable<'a> {
    build: &'a BuildName,
    #[serde(rename = "mod")]
    mod_id: &'a ModId,
}

/// Copies a validated image to `pages/<owner>/<sha256>.<png|jpg>` and returns that public path.
fn stage(source: &Path, pages: &Path, owner: &str) -> io::Result<String> {
    let bytes = fs::read(source)?;
    // Select the public extension from the bytes, not the author's filename.
    let extension = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        "jpg"
    } else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected a PNG or JPEG image",
        ));
    };
    let digest = sunrise_release_sign::sha256_hex(&bytes);
    let file = format!("{digest}.{extension}");
    fs::write(pages.join(owner).join(&file), bytes)?;
    Ok(format!("pages/{owner}/{file}"))
}

pub fn write(
    registry: &Registry,
    checkout: &Path,
    serial: u64,
    generated: &str,
    downloads: &Downloads,
    dest: &Path,
) -> io::Result<()> {
    fs::create_dir_all(dest)?;
    let pages = dest.join("pages");
    // A publish never mixes the current page set with images in an earlier output.
    fs::create_dir(&pages)?;
    let listed = || {
        registry
            .projects
            .values()
            .filter(|entry| !entry.releases.is_empty())
            .filter_map(|entry| entry.page.as_ref().map(|page| (entry, page)))
    };
    let own_verdicts: Vec<dependency::Listed<'_>> = listed()
        .flat_map(|(entry, _)| {
            let fit = registry.fits.get(&entry.project.id);
            entry.releases.values().map(move |release| {
                let row = fit.and_then(|rows| rows.get(&release.version));
                dependency::Listed {
                    project: &entry.project.id,
                    mod_id: &entry.project.mod_id,
                    release,
                    fits: registry
                        .builds
                        .iter()
                        .map(|build| fit::verdict(row, release, build))
                        .collect(),
                }
            })
        })
        .collect();
    // In the order of `own_verdicts`, which is the order the releases are written below.
    let mut dependency_unavailable =
        dependency::unavailable(&own_verdicts, &registry.revoked).into_iter();
    let projects = listed()
        .map(|(entry, page)| {
            let project = &entry.project;
            let id = project.id.as_str();
            let source = checkout.join("registry/projects").join(id).join("page");
            fs::create_dir(pages.join(id))?;
            let stage = |path: &RelativePath| stage(&source.join(path.as_str()), &pages, id);
            let fit = registry.fits.get(&project.id);
            Ok(IndexProject {
                id: &project.id,
                slug: &project.slug,
                mod_id: &project.mod_id,
                kind: project.kind,
                name: &page.name,
                summary: &page.summary,
                description: &page.description,
                authors: &page.authors,
                owners: &project.owners,
                license: &page.license,
                homepage: page.homepage.as_ref(),
                issues: page.issues.as_ref(),
                source: page.source.as_ref(),
                icon: stage(&page.icon)?,
                screenshots: page
                    .screenshots
                    .iter()
                    .map(|shot| {
                        Ok(IndexScreenshot {
                            path: stage(&shot.path)?,
                            caption: &shot.caption,
                        })
                    })
                    .collect::<io::Result<_>>()?,
                categories: &page.categories,
                repository: IndexRepository {
                    id: project.repository,
                    name: &entry.repository_name,
                    path: &project.path,
                },
                workflow: &project.workflow,
                releases: entry
                    .releases
                    .values()
                    .map(|release| {
                        let row = fit.and_then(|rows| rows.get(&release.version));
                        let verdicts = |fits| {
                            registry
                                .builds
                                .iter()
                                .filter(|build| fit::verdict(row, release, build) == Some(fits))
                                .map(|build| &build.id)
                                .collect()
                        };
                        IndexRelease {
                            version: &release.version,
                            published: release.published.date(),
                            sunrise: &release.sunrise,
                            workflow: &release.workflow,
                            repository: release.repository,
                            fits: verdicts(true),
                            does_not_fit: verdicts(false),
                            file: &release.file,
                            dependencies: &release.dependencies,
                            jars: &release.jars,
                            dependency_unavailable: dependency_unavailable
                                .next()
                                .into_iter()
                                .flatten()
                                .map(|(build, mod_id)| DependencyUnavailable {
                                    build: &registry.builds[build].id,
                                    mod_id,
                                })
                                .collect(),
                            jar_unavailable: release
                                .jars
                                .iter()
                                .filter(|jar| registry.unlisted_jars.contains(jar.sha512()))
                                .collect(),
                        }
                    })
                    .collect(),
                downloads: downloads.projects.get(project.id.as_str()).copied(),
            })
        })
        .collect::<io::Result<Vec<_>>>()?;
    let listed: BTreeSet<&str> = projects.iter().map(|project| project.id.as_str()).collect();
    let collections = registry
        .collections
        .iter()
        .filter_map(|(id, entry)| {
            // A member appears once its project is listed. The card still needs what every
            // collection needs: two members and one selected by default.
            let members: Vec<_> = entry
                .collection
                .member
                .iter()
                .filter(|member| listed.contains(member.project.as_str()))
                .collect();
            (members.len() >= 2 && members.iter().any(|member| member.default))
                .then_some((id, entry, members))
        })
        .map(|(id, entry, members)| {
            fs::create_dir(pages.join(id.as_str()))?;
            let icon = checkout
                .join("registry/collections")
                .join(id.as_str())
                .join("icon.png");
            Ok(IndexCollection {
                id,
                name: &entry.collection.name,
                summary: &entry.collection.summary,
                description: &entry.collection.description,
                publisher: &entry.publisher,
                icon: stage(&icon, &pages, id.as_str())?,
                members,
                downloads: downloads.collection(id.as_str()).map(|(n, _)| n),
                counter: downloads.collection(id.as_str()).map(|(_, url)| url),
            })
        })
        .collect::<io::Result<_>>()?;
    let index = Index {
        schema: 2,
        serial,
        generated,
        builds: registry
            .builds
            .iter()
            .map(|build| Build {
                id: build.id.clone(),
                commit: build.commit.clone(),
            })
            .collect(),
        categories: &registry.categories,
        projects,
        collections,
        revoked: &registry.revoked,
    };
    // Rename over the destination so an existing index.json symlink is never followed.
    let mut output = tempfile::NamedTempFile::new_in(dest)?;
    let mut writer = io::BufWriter::new(output.as_file_mut());
    serde_json::to_writer_pretty(&mut writer, &index)?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    drop(writer);
    output.persist(dest.join("index.json"))?;
    Ok(())
}
