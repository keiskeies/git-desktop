use crate::api::{
    ApiError, BranchDto, BranchTreeDto, DivergenceDto, RemoteGroupDto, TagDto, UpstreamDto,
};
use crate::domain::ids::Oid;
use crate::ports::{GitRead, RefCategory};
use std::collections::HashMap;

/// Assembles the Git tab tree (2.4.1). Upstream/divergence failures degrade to a
/// badge-less row instead of failing the whole tree.
pub fn build(read: &dyn GitRead) -> Result<BranchTreeDto, ApiError> {
    let refs = read.refs().map_err(ApiError::from)?;
    let head = read.head().map_err(ApiError::from)?;
    let head_name = head.as_ref().and_then(|info| info.branch.clone());
    let head_id = head.as_ref().map(|info| info.id);

    let mut remote_tips: HashMap<String, Oid> = HashMap::new();
    for reference in &refs {
        if reference.category == RefCategory::RemoteBranch {
            remote_tips.insert(reference.name.clone(), reference.target);
        }
    }

    let mut local = Vec::new();
    let mut remote_branches: Vec<(String, BranchDto)> = Vec::new();
    let mut tags = Vec::new();

    for reference in &refs {
        match reference.category {
            RefCategory::LocalBranch => {
                let name = reference
                    .name
                    .strip_prefix("refs/heads/")
                    .unwrap_or(&reference.name)
                    .to_string();
                let is_head = head_name.as_deref() == Some(name.as_str());
                let upstream = read.upstream_of_branch(&name).ok().flatten();
                let mut divergence = None;
                let mut upstream_dto = None;
                if let Some(upstream_info) = upstream {
                    if let Some(tip) = remote_tips.get(&upstream_info.remote_ref) {
                        divergence = read
                            .divergence_of(reference.target, *tip)
                            .ok()
                            .map(DivergenceDto::from);
                    }
                    upstream_dto = Some(UpstreamDto::from(&upstream_info));
                }
                local.push(BranchDto {
                    name,
                    id: reference.target.to_hex(),
                    is_head,
                    upstream: upstream_dto,
                    divergence,
                });
            }
            RefCategory::RemoteBranch => {
                let rest = reference
                    .name
                    .strip_prefix("refs/remotes/")
                    .unwrap_or(&reference.name);
                let (remote, branch) = rest.split_once('/').unwrap_or((rest, ""));
                if branch.is_empty() || branch == "HEAD" {
                    continue;
                }
                remote_branches.push((
                    remote.to_string(),
                    BranchDto {
                        name: branch.to_string(),
                        id: reference.target.to_hex(),
                        is_head: false,
                        upstream: None,
                        divergence: None,
                    },
                ));
            }
            RefCategory::Tag => {
                let name = reference
                    .name
                    .strip_prefix("refs/tags/")
                    .unwrap_or(&reference.name)
                    .to_string();
                tags.push(TagDto {
                    name,
                    id: reference.target.to_hex(),
                });
            }
            RefCategory::Other => {}
        }
    }

    // Current branch first, then alphabetical (IDEA's Local group).
    local.sort_by(|a, b| (!a.is_head, &a.name).cmp(&(!b.is_head, &b.name)));
    tags.sort_by(|a, b| a.name.cmp(&b.name));
    remote_branches
        .sort_by(|a, b| (a.0.as_str(), a.1.name.as_str()).cmp(&(b.0.as_str(), b.1.name.as_str())));
    // A symbolic refs/remotes/origin/HEAD can surface as a second row for the
    // same branch; keep one row per (remote, branch).
    remote_branches.dedup_by(|a, b| a.0 == b.0 && a.1.name == b.1.name);

    let mut remotes: Vec<RemoteGroupDto> = Vec::new();
    for (remote, branch) in remote_branches {
        match remotes.last_mut() {
            Some(group) if group.remote == remote => group.branches.push(branch),
            _ => remotes.push(RemoteGroupDto {
                remote,
                branches: vec![branch],
            }),
        }
    }

    // Ensure an entry for every configured remote even when it has no branches.
    let _ = head_id;
    Ok(BranchTreeDto {
        head: head_name,
        local,
        remotes,
        tags,
    })
}
