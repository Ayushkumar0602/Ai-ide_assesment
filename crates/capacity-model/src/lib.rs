#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Eight canonical workload profiles defined in P15 & production-plan.md 11.2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkloadProfile {
    IdleIde,
    IdeTerminal,
    IdeOneLsp,
    IdeBackendProcess,
    IdeFrontendHmrPreview,
    IdeDatabase,
    IdeTestBuild,
    FullstackMixed,
}

/// Measured per-workspace resource consumption for a single workload profile.
/// Values must come from empirical benchmarks rather than assumed estimates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeasuredProfileCost {
    pub cpu_millicores: u64,
    pub ram_mib: u64,
    pub disk_mib: u64,
    pub iops: u64,
    pub file_descriptors: u64,
    pub db_connections: u64,
    pub gateway_connections: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostAllocatable {
    pub cpu_millicores: u64,
    pub ram_mib: u64,
    pub disk_mib: u64,
    pub iops: u64,
    pub file_descriptors: u64,
    pub max_pods: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FleetRequirement {
    pub total_cpu_millicores: u64,
    pub total_ram_mib: u64,
    pub total_disk_mib: u64,
    pub total_iops: u64,
    pub total_fds: u64,
    pub total_db_connections: u64,
    pub total_gateway_connections: u64,
    pub hosts_required: u64,
    pub limiting_dimension: &'static str,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum CapacityError {
    #[error("missing measured profile cost for {0:?}")]
    MissingProfile(WorkloadProfile),
    #[error("allocatable host resource '{0}' must be > 0")]
    InvalidHostAllocatable(&'static str),
    #[error("cell capacity saturated: {0}")]
    AdmissionRejected(String),
}

/// Computes fleet requirements across every independent bottleneck dimension
/// using `required_r = sum(workspaces[p] * measured_r[p]) + overhead_r + headroom_r`.
pub fn calculate_fleet_requirement(
    mix: &BTreeMap<WorkloadProfile, u64>,
    measured: &BTreeMap<WorkloadProfile, MeasuredProfileCost>,
    platform_overhead: &MeasuredProfileCost,
    headroom_percent: u64,
    host: &HostAllocatable,
) -> Result<FleetRequirement, CapacityError> {
    if host.cpu_millicores == 0 {
        return Err(CapacityError::InvalidHostAllocatable("cpu_millicores"));
    }
    if host.ram_mib == 0 {
        return Err(CapacityError::InvalidHostAllocatable("ram_mib"));
    }
    if host.disk_mib == 0 {
        return Err(CapacityError::InvalidHostAllocatable("disk_mib"));
    }
    if host.iops == 0 {
        return Err(CapacityError::InvalidHostAllocatable("iops"));
    }
    if host.file_descriptors == 0 {
        return Err(CapacityError::InvalidHostAllocatable("file_descriptors"));
    }
    if host.max_pods == 0 {
        return Err(CapacityError::InvalidHostAllocatable("max_pods"));
    }

    let mut cpu = platform_overhead.cpu_millicores;
    let mut ram = platform_overhead.ram_mib;
    let mut disk = platform_overhead.disk_mib;
    let mut iops = platform_overhead.iops;
    let mut fds = platform_overhead.file_descriptors;
    let mut db_conns = platform_overhead.db_connections;
    let mut gw_conns = platform_overhead.gateway_connections;
    let mut total_ws = 0u64;

    for (profile, count) in mix {
        let cost = measured
            .get(profile)
            .ok_or(CapacityError::MissingProfile(*profile))?;
        cpu += cost.cpu_millicores * count;
        ram += cost.ram_mib * count;
        disk += cost.disk_mib * count;
        iops += cost.iops * count;
        fds += cost.file_descriptors * count;
        db_conns += cost.db_connections * count;
        gw_conns += cost.gateway_connections * count;
        total_ws += count;
    }

    let apply_headroom = |val: u64| val + (val * headroom_percent) / 100;
    let total_cpu_millicores = apply_headroom(cpu);
    let total_ram_mib = apply_headroom(ram);
    let total_disk_mib = apply_headroom(disk);
    let total_iops = apply_headroom(iops);
    let total_fds = apply_headroom(fds);
    let total_db_connections = apply_headroom(db_conns);
    let total_gateway_connections = apply_headroom(gw_conns);

    let candidates = [
        ("cpu", total_cpu_millicores.div_ceil(host.cpu_millicores)),
        ("ram", total_ram_mib.div_ceil(host.ram_mib)),
        ("disk", total_disk_mib.div_ceil(host.disk_mib)),
        ("iops", total_iops.div_ceil(host.iops)),
        (
            "file_descriptors",
            total_fds.div_ceil(host.file_descriptors),
        ),
        ("max_pods", total_ws.div_ceil(host.max_pods)),
    ];

    let (limiting_dimension, hosts_required) = candidates
        .into_iter()
        .max_by_key(|(_, h)| *h)
        .unwrap_or(("cpu", 0));

    Ok(FleetRequirement {
        total_cpu_millicores,
        total_ram_mib,
        total_disk_mib,
        total_iops,
        total_fds,
        total_db_connections,
        total_gateway_connections,
        hosts_required,
        limiting_dimension,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdmissionOutcome {
    Admitted,
    Queued { position: usize },
    Rejected,
}

/// Admission controller protecting active workspaces from cell overload.
pub struct CellAdmissionController {
    max_active_workspaces: usize,
    max_queue_depth: usize,
    active_workspaces: usize,
    queued_requests: usize,
}

impl CellAdmissionController {
    #[must_use]
    pub const fn new(max_active_workspaces: usize, max_queue_depth: usize) -> Self {
        Self {
            max_active_workspaces,
            max_queue_depth,
            active_workspaces: 0,
            queued_requests: 0,
        }
    }

    pub fn request_admission(&mut self) -> AdmissionOutcome {
        if self.active_workspaces < self.max_active_workspaces {
            self.active_workspaces += 1;
            AdmissionOutcome::Admitted
        } else if self.queued_requests < self.max_queue_depth {
            self.queued_requests += 1;
            AdmissionOutcome::Queued {
                position: self.queued_requests,
            }
        } else {
            AdmissionOutcome::Rejected
        }
    }

    pub fn release_active(&mut self) {
        self.active_workspaces = self.active_workspaces.saturating_sub(1);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchitectureCostComparison {
    pub total_candidates: u64,
    pub active_execution_ratio_percent: u64,
    pub always_on_code_server_ram_mib: u64,
    pub thin_shell_on_demand_ram_mib: u64,
    pub ram_savings_percent: u64,
}

/// Models the infra cost savings of ADR-001 (Thin Browser Monaco IDE) + ADR-012 (On-Demand Compute)
/// versus always-on server IDE containers.
#[must_use]
pub fn compare_ide_cost_models(
    total_candidates: u64,
    active_execution_ratio_percent: u64,
    code_server_ram_mib_per_ws: u64,
    on_demand_sandbox_ram_mib: u64,
    control_plane_ram_per_1k_mib: u64,
) -> ArchitectureCostComparison {
    let always_on_code_server_ram_mib = total_candidates * code_server_ram_mib_per_ws;
    let active_exec_count =
        (total_candidates * active_execution_ratio_percent.min(100)).div_ceil(100);
    let thin_shell_on_demand_ram_mib = (active_exec_count * on_demand_sandbox_ram_mib)
        + (total_candidates.div_ceil(1000) * control_plane_ram_per_1k_mib);
    let saved = always_on_code_server_ram_mib.saturating_sub(thin_shell_on_demand_ram_mib);
    let ram_savings_percent = (saved * 100)
        .checked_div(always_on_code_server_ram_mib)
        .unwrap_or(0);
    ArchitectureCostComparison {
        total_candidates,
        active_execution_ratio_percent,
        always_on_code_server_ram_mib,
        thin_shell_on_demand_ram_mib,
        ram_savings_percent,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fleet_sizing_identifies_first_saturated_bottleneck_and_admission_bounds() {
        let mut measured = BTreeMap::new();
        measured.insert(
            WorkloadProfile::FullstackMixed,
            MeasuredProfileCost {
                cpu_millicores: 500,
                ram_mib: 1024,
                disk_mib: 2048,
                iops: 100,
                file_descriptors: 2000,
                db_connections: 5,
                gateway_connections: 4,
            },
        );

        let mut mix = BTreeMap::new();
        mix.insert(WorkloadProfile::FullstackMixed, 100);

        let req = calculate_fleet_requirement(
            &mix,
            &measured,
            &MeasuredProfileCost {
                cpu_millicores: 2000,
                ram_mib: 2048,
                disk_mib: 4096,
                iops: 100,
                file_descriptors: 1000,
                db_connections: 0,
                gateway_connections: 0,
            },
            20,
            &HostAllocatable {
                cpu_millicores: 16_000,
                ram_mib: 32_768,
                disk_mib: 500_000,
                iops: 50_000,
                file_descriptors: 1_000_000,
                max_pods: 50,
            },
        )
        .unwrap();

        assert_eq!(req.limiting_dimension, "ram");
        assert_eq!(req.hosts_required, 4);

        let mut adm = CellAdmissionController::new(1, 1);
        assert_eq!(adm.request_admission(), AdmissionOutcome::Admitted);
        assert_eq!(
            adm.request_admission(),
            AdmissionOutcome::Queued { position: 1 }
        );
        assert_eq!(adm.request_admission(), AdmissionOutcome::Rejected);
    }

    #[test]
    fn thin_shell_on_demand_saves_majority_of_ram_over_always_on_code_server() {
        let cmp = compare_ide_cost_models(1000, 15, 1024, 256, 512);
        assert_eq!(cmp.always_on_code_server_ram_mib, 1_024_000);
        assert_eq!(cmp.thin_shell_on_demand_ram_mib, 150 * 256 + 512);
        assert!(cmp.ram_savings_percent >= 95);

        let zero = compare_ide_cost_models(0, 15, 1024, 256, 512);
        assert_eq!(zero.always_on_code_server_ram_mib, 0);
        assert_eq!(zero.ram_savings_percent, 0);
    }
}
