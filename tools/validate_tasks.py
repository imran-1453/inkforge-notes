#!/usr/bin/env python3
"""Offline taskboard, playbook, and spec dependency validator for InkForge Notes.

Pure Python standard library (zero external dependencies, zero network/GitHub calls).
Verifies:
  1. Exact 43 canonical tasks (T-001..T-043) with exact phase totals (24/12/7).
  2. Valid statuses (Todo/Done), valid dependency targets, and phase ordering (dep.phase <= task.phase).
  3. DFS cycle detection (0 cycles).
  4. 100% dependency and phase parity across docs/TASKBOARD.md,
     docs/playbooks/DEV_A_IMRAN_PLAYBOOK.md, docs/playbooks/DEV_B_SULEYMAN_PLAYBOOK.md,
     and docs/specs/05..08*.md.
  5. Every newly finished task has docs/handoff/T-XXX.md that states how the feature is
     reached inside the app and what was tried on screen.
  6. --next A / --next B offline recommender with per-developer phase ordering
     WITHOUT any global phase lock (each developer finishes their own lowest open
     phase first, then flows straight into their next phase — e.g. Dev B moves from
     Faz 1 into Faz 2 after T-024..T-028 without waiting for Dev A's Faz 1 tasks,
     while staying in Faz 2 with WAIT if their only remaining Faz 2 task is blocked
     on a cross-dev dependency instead of jumping prematurely to Faz 3).
"""

from __future__ import annotations

import argparse
import re
import sys
from dataclasses import dataclass
from pathlib import Path
from typing import Dict, Iterable, List, Optional, Set, Tuple

TASK_ID_RE = re.compile(r"T-\d{3}")
PHASE_RE = re.compile(r"Faz\s+(\d)")
EXPECTED_IDS: Set[str] = {f"T-{i:03d}" for i in range(1, 44)}
EXPECTED_PHASE_TOTALS: Dict[int, Tuple[int, int, int]] = {
    # phase: (total, dev_a, dev_b)
    1: (24, 19, 5),
    2: (12, 4, 8),
    3: (7, 1, 6),
}
# Shared tasks that join both developers' work on an `integration/*` branch.
# They are listed in Dev A's playbook and need both developers' approval.
INTEGRATION_TASKS: Set[str] = {"T-043"}
# Finished before the on-screen rule existed; their handoff files are immutable.
HANDOFF_RULE_EXEMPT: Set[str] = {
    *(f"T-{i:03d}" for i in range(1, 15)),
    *(f"T-{i:03d}" for i in range(24, 28)),
}
CONNECTION_LABEL = "- **Uygulamaya Bağlantı:**"
SCREEN_LABEL = "- **Ekranda Deneme:**"


@dataclass(frozen=True)
class TaskRecord:
    task_id: str
    phase: int
    deps: Tuple[str, ...]
    status: str
    owner: str
    area: str = ""


def owner_of(task_id: str) -> str:
    if task_id in INTEGRATION_TASKS:
        return "A"
    num = int(task_id.split("-")[1])
    return "A" if num <= 23 else "B"


def extract_ids(text: str) -> Set[str]:
    return set(TASK_ID_RE.findall(text))


def read_text(path: Path) -> str:
    return path.read_text(encoding="utf-8-sig")


def parse_taskboard(path: Path, errors: List[str]) -> Dict[str, TaskRecord]:
    tasks: Dict[str, TaskRecord] = {}
    if not path.exists():
        errors.append(f"Missing TASKBOARD file: {path}")
        return tasks

    for lineno, line in enumerate(read_text(path).splitlines(), start=1):
        if not re.match(r"^\|\s*`T-\d{3}`\s*\|", line):
            continue
        cols = [c.strip() for c in re.split(r"(?<!\\)\|", line)[1:-1]]
        if len(cols) < 8:
            errors.append(f"{path}:{lineno}: expected >= 8 columns, got {len(cols)}")
            continue
        task_id = cols[0].strip("`").strip()
        phase_col = cols[1]
        deps_col = cols[4]
        status_col = cols[7].strip("`").strip()

        if task_id in tasks:
            errors.append(f"{path}:{lineno}: duplicate task {task_id}")
            continue

        phase_match = PHASE_RE.search(phase_col)
        if not phase_match:
            errors.append(f"{path}:{lineno}: cannot parse phase from '{phase_col}' for {task_id}")
            continue
        phase = int(phase_match.group(1))

        if status_col not in ("Todo", "Done"):
            errors.append(f"{path}:{lineno}: invalid status '{status_col}' for {task_id} (expected Todo or Done)")
            continue

        deps = tuple(sorted(extract_ids(deps_col)))
        tasks[task_id] = TaskRecord(
            task_id=task_id,
            phase=phase,
            deps=deps,
            status=status_col,
            owner=owner_of(task_id),
            area=cols[5],
        )

    missing = sorted(EXPECTED_IDS - set(tasks))
    extra = sorted(set(tasks) - EXPECTED_IDS)
    if missing:
        errors.append(f"TASKBOARD missing tasks ({len(missing)}): {', '.join(missing)}")
    if extra:
        errors.append(f"TASKBOARD unexpected tasks ({len(extra)}): {', '.join(extra)}")

    return tasks


def detect_cycles_dfs(tasks: Dict[str, TaskRecord]) -> List[List[str]]:
    """Run iterative/recursive 3-color DFS over the task dependency graph."""
    # 0 = unvisited, 1 = visiting (on stack), 2 = visited
    color: Dict[str, int] = {tid: 0 for tid in tasks}
    stack: List[str] = []
    cycles: List[List[str]] = []

    def dfs(node: str) -> None:
        color[node] = 1
        stack.append(node)
        for dep in tasks[node].deps:
            if dep not in tasks:
                continue
            if color[dep] == 1:
                idx = stack.index(dep)
                cycles.append(stack[idx:] + [dep])
            elif color[dep] == 0:
                dfs(dep)
        stack.pop()
        color[node] = 2

    for tid in sorted(tasks):
        if color[tid] == 0:
            dfs(tid)

    return cycles


def parse_playbook_dep_clause(line: str) -> Set[str]:
    """Extract required dependency IDs from a '- **Bağımlılık Kontrolü:** ...' line."""
    body = line.split("Bağımlılık Kontrolü:", 1)[1].strip()
    body = re.sub(r"^\*\*\s*", "", body)
    if body.lower().startswith("yok"):
        return set()
    if "`main`" in body:
        clause = body.split("`main`", 1)[0]
    else:
        clause = body.split(".", 1)[0]
    return extract_ids(clause)


def validate_playbooks(root: Path, tasks: Dict[str, TaskRecord], errors: List[str]) -> int:
    playbook_specs = [
        ("A", root / "docs" / "playbooks" / "DEV_A_IMRAN_PLAYBOOK.md"),
        ("B", root / "docs" / "playbooks" / "DEV_B_SULEYMAN_PLAYBOOK.md"),
    ]
    seen_deps: Set[str] = set()
    seen_phases: Set[str] = set()

    for expected_owner, path in playbook_specs:
        if not path.exists():
            errors.append(f"Missing playbook: {path}")
            continue
        current_id: Optional[str] = None
        for lineno, line in enumerate(read_text(path).splitlines(), start=1):
            heading_match = re.match(r"^###\s+`(T-\d{3})`(.*)$", line)
            if heading_match:
                current_id = heading_match.group(1)
                rest = heading_match.group(2)
                if current_id not in tasks:
                    errors.append(f"{path.name}:{lineno}: unknown task {current_id}")
                    continue
                if owner_of(current_id) != expected_owner:
                    errors.append(
                        f"{path.name}:{lineno}: {current_id} belongs to Dev {owner_of(current_id)}, not Dev {expected_owner}"
                    )
                phase_match = PHASE_RE.search(rest)
                if not phase_match:
                    errors.append(f"{path.name}:{lineno}: missing [Faz N ...] tag in heading for {current_id}")
                else:
                    pb_phase = int(phase_match.group(1))
                    if pb_phase != tasks[current_id].phase:
                        errors.append(
                            f"{path.name}:{lineno}: phase mismatch for {current_id}: "
                            f"playbook=Faz {pb_phase}, TASKBOARD=Faz {tasks[current_id].phase}"
                        )
                    seen_phases.add(current_id)
                continue

            if "Bağımlılık Kontrolü:" in line:
                if current_id is None:
                    errors.append(f"{path.name}:{lineno}: Bağımlılık Kontrolü found before any task heading")
                    continue
                if current_id in seen_deps:
                    errors.append(f"{path.name}:{lineno}: duplicate Bağımlılık Kontrolü for {current_id}")
                    continue
                pb_deps = parse_playbook_dep_clause(line)
                board_deps = set(tasks[current_id].deps)
                if pb_deps != board_deps:
                    errors.append(
                        f"{path.name}:{lineno}: dependency mismatch for {current_id}: "
                        f"playbook={sorted(pb_deps)}, TASKBOARD={sorted(board_deps)}"
                    )
                seen_deps.add(current_id)

    missing_pb_deps = sorted(EXPECTED_IDS - seen_deps)
    missing_pb_phases = sorted(EXPECTED_IDS - seen_phases)
    if missing_pb_deps:
        errors.append(f"Playbooks missing Bağımlılık Kontrolü for: {', '.join(missing_pb_deps)}")
    if missing_pb_phases:
        errors.append(f"Playbooks missing heading phase tag for: {', '.join(missing_pb_phases)}")
    return len(seen_deps)


def validate_specs(root: Path, tasks: Dict[str, TaskRecord], errors: List[str]) -> int:
    spec_files = sorted((root / "docs" / "specs").glob("0[5-8]_*.md"))
    if len(spec_files) != 4:
        errors.append(f"Expected 4 spec files (05..08), found {len(spec_files)}")
        return 0

    seen_specs: Set[str] = set()
    for path in spec_files:
        current_id: Optional[str] = None
        for lineno, line in enumerate(read_text(path).splitlines(), start=1):
            sec_match = re.match(r"^##\s+`(T-\d{3})`", line)
            if sec_match:
                current_id = sec_match.group(1)
                continue

            # Specs 05 & 06 summary dependency table: | **`T-024`** | ... | <Ön Koşul> | ... |
            table_match = re.match(r"^\|\s*\*\*`(T-\d{3})`\*\*\s*\|", line)
            if table_match and lineno < 80:
                tid = table_match.group(1)
                cols = [c.strip() for c in re.split(r"(?<!\\)\|", line)[1:-1]]
                if len(cols) < 4:
                    errors.append(f"{path.name}:{lineno}: malformed dependency table row for {tid}")
                    continue
                spec_deps = extract_ids(cols[3])
                board_deps = set(tasks[tid].deps) if tid in tasks else set()
                if spec_deps != board_deps:
                    errors.append(
                        f"{path.name}:{lineno}: dependency mismatch for {tid}: "
                        f"spec={sorted(spec_deps)}, TASKBOARD={sorted(board_deps)}"
                    )
                seen_specs.add(tid)
                continue

            # Specs 07 & 08 per-task dependency bullet: - **Bağımlılıklar:** ...
            if line.startswith("- **Bağımlılıklar:"):
                if current_id is None:
                    errors.append(f"{path.name}:{lineno}: Bağımlılıklar line outside task section")
                    continue
                first_sentence = line.split("Bağımlılıklar:", 1)[1].split(".", 1)[0]
                spec_deps = extract_ids(first_sentence)
                board_deps = set(tasks[current_id].deps) if current_id in tasks else set()
                if spec_deps != board_deps:
                    errors.append(
                        f"{path.name}:{lineno}: dependency mismatch for {current_id}: "
                        f"spec={sorted(spec_deps)}, TASKBOARD={sorted(board_deps)}"
                    )
                seen_specs.add(current_id)

    expected_dev_b = {tid for tid in EXPECTED_IDS if owner_of(tid) == "B"}
    missing_specs = sorted(expected_dev_b - seen_specs)
    if missing_specs:
        errors.append(f"Specs 05..08 missing dependency declarations for: {', '.join(missing_specs)}")
    return len(seen_specs)


def validate_graph_rules(tasks: Dict[str, TaskRecord], errors: List[str]) -> List[List[str]]:
    # Phase counts
    for phase, (exp_total, exp_a, exp_b) in EXPECTED_PHASE_TOTALS.items():
        phase_tasks = [t for t in tasks.values() if t.phase == phase]
        got_total = len(phase_tasks)
        got_a = sum(1 for t in phase_tasks if t.owner == "A")
        got_b = sum(1 for t in phase_tasks if t.owner == "B")
        if (got_total, got_a, got_b) != (exp_total, exp_a, exp_b):
            errors.append(
                f"Faz {phase} count mismatch: got total={got_total} (A={got_a}, B={got_b}), "
                f"expected total={exp_total} (A={exp_a}, B={exp_b})"
            )

    # Dependency existence, self-loops, phase ordering, Done prerequisite integrity
    for tid in sorted(tasks):
        task = tasks[tid]
        for dep in task.deps:
            if dep == tid:
                errors.append(f"Self-dependency on {tid}")
                continue
            if dep not in tasks:
                errors.append(f"{tid} depends on unknown task {dep}")
                continue
            if tasks[dep].phase > task.phase:
                errors.append(
                    f"Phase inversion: {tid} (Faz {task.phase}) depends on {dep} (Faz {tasks[dep].phase})"
                )
            if task.status == "Done" and tasks[dep].status != "Done":
                errors.append(f"Status integrity error: {tid} is Done but prerequisite {dep} is {tasks[dep].status}")

    cycles = detect_cycles_dfs(tasks)
    for cycle in cycles:
        errors.append(f"Dependency cycle detected: {' -> '.join(cycle)}")
    return cycles


def handoff_field(text: str, label: str) -> Optional[str]:
    """Return the text after `label`, or None if the line is missing."""
    for line in text.splitlines():
        if line.startswith(label):
            return line[len(label):].strip().replace("`", "")
    return None


def has_screen(task: TaskRecord) -> bool:
    """Tasks that change something the user sees. Metal/ alone is renderer plumbing."""
    dirs = re.findall(r"apple/InkForgeApp/(\w*)", task.area)
    return any(d != "Metal" for d in dirs) or "crates/ink-sandbox" in task.area


def validate_handoffs(root: Path, tasks: Dict[str, TaskRecord], errors: List[str]) -> int:
    checked = 0
    for tid in sorted(tasks):
        task = tasks[tid]
        if task.status != "Done" or tid in HANDOFF_RULE_EXEMPT:
            continue
        checked += 1
        path = root / "docs" / "handoff" / f"{tid}.md"
        if not path.exists():
            errors.append(f"{tid} is Done but docs/handoff/{tid}.md is missing")
            continue
        text = read_text(path)

        connection = handoff_field(text, CONNECTION_LABEL)
        if not connection or not re.match(r"(BAĞLANDI|BAĞLANMADI)\b", connection):
            errors.append(f"{path.name}: '{CONNECTION_LABEL}' must start with BAĞLANDI or BAĞLANMADI")
        elif connection.startswith("BAĞLANMADI"):
            if tid in INTEGRATION_TASKS:
                errors.append(f"{path.name}: {tid} exists to connect the app, so it cannot be BAĞLANMADI")
            elif not (extract_ids(connection) & set(tasks)) - {tid}:
                errors.append(f"{path.name}: BAĞLANMADI must name the T-XXX task that will connect it")

        screen = handoff_field(text, SCREEN_LABEL)
        lowered = (screen or "").lower()
        if not screen or screen.startswith("<"):
            errors.append(f"{path.name}: '{SCREEN_LABEL}' is missing or empty")
        elif "denenmedi" in lowered:
            errors.append(f"{path.name}: {tid} was not tried on screen, so it cannot be Done")
        elif lowered.startswith("ekranı yok") and has_screen(task):
            errors.append(f"{path.name}: {tid} changes what the user sees; describe what was tried on screen")
    return checked


def next_phase_state(
    tasks: Dict[str, TaskRecord],
    role: str,
    exclude: Optional[Set[str]] = None,
) -> Tuple[Optional[int], List[TaskRecord], List[Tuple[str, Tuple[str, ...]]]]:
    """Compute per-developer active phase, unblocked tasks in that phase, and blockers.

    Per-developer phase ordering WITHOUT a global phase lock:
      1. Find `role`'s OWN lowest phase that still has at least one `Todo` task owned by `role`.
      2. Return ONLY dependency-unblocked `Todo` tasks from THAT phase (minus `exclude`).
      3. Never jump ahead to a higher phase while `role` still has unfinished tasks in a lower
         phase (e.g. if Dev B's only remaining Faz 2 task T-039 is blocked on Dev A's T-011,
         return ready=[] in Faz 2 so callers emit WAIT instead of jumping to Faz 3).
      4. Once ALL of `role`'s tasks in Faz N are `Done`, `role`'s lowest open phase immediately
         becomes Faz N+1 regardless of where the other developer is (NO global deadlock!).
    """
    excluded = exclude or set()
    open_for_role = [t for t in tasks.values() if t.owner == role and t.status == "Todo"]
    if not open_for_role:
        return None, [], []

    active_phase = min(t.phase for t in open_for_role)
    phase_tasks = sorted(
        (t for t in open_for_role if t.phase == active_phase),
        key=lambda t: t.task_id,
    )

    ready: List[TaskRecord] = []
    blockers: List[Tuple[str, Tuple[str, ...]]] = []
    for task in phase_tasks:
        pending_deps = tuple(d for d in task.deps if tasks[d].status != "Done")
        if not pending_deps and task.task_id not in excluded:
            ready.append(task)
        else:
            blockers.append((task.task_id, pending_deps))

    return active_phase, ready, blockers


def eligible_tasks(
    tasks: Dict[str, TaskRecord],
    role: str,
    exclude: Optional[Set[str]] = None,
) -> List[TaskRecord]:
    """Return dependency-unblocked Todo tasks in `role`'s own lowest open phase."""
    _, ready, _ = next_phase_state(tasks, role, exclude=exclude)
    return ready


def format_wait_detail(
    tasks: Dict[str, TaskRecord],
    blockers: List[Tuple[str, Tuple[str, ...]]],
    exclude: Set[str],
) -> str:
    parts: List[str] = []
    for tid, pending_deps in blockers:
        if tid in exclude and not pending_deps:
            parts.append(f"{tid} (open PR)")
        elif pending_deps:
            dep_str = ", ".join(f"{d} [Dev {tasks[d].owner}]" for d in pending_deps)
            parts.append(f"{tid} waiting on {dep_str}")
    return "; ".join(parts) if parts else "none"


def main(argv: Optional[Iterable[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Offline validator for InkForge Notes TASKBOARD, playbooks, and specs 05..08."
    )
    parser.add_argument(
        "--next",
        choices=["A", "B"],
        help="Recommend next unblocked task in Dev A or Dev B's own lowest open phase (NO global phase lock).",
    )
    parser.add_argument(
        "--exclude",
        default="",
        help="Optional comma-separated task IDs to skip (e.g. tasks with open PRs from `gh pr list --state open`).",
    )
    parser.add_argument(
        "--root",
        type=Path,
        default=Path(__file__).resolve().parent.parent,
        help="Repository root directory (defaults to parent of tools/).",
    )
    args = parser.parse_args(list(argv) if argv is not None else None)

    root = args.root.resolve()
    errors: List[str] = []

    tasks = parse_taskboard(root / "docs" / "TASKBOARD.md", errors)
    cycles = validate_graph_rules(tasks, errors) if tasks else []
    pb_count = validate_playbooks(root, tasks, errors) if tasks else 0
    spec_count = validate_specs(root, tasks, errors) if tasks else 0
    handoff_count = validate_handoffs(root, tasks, errors) if tasks else 0

    if errors:
        print(f"FAIL: {len(errors)} validation error(s) found:")
        for err in errors:
            print(f"  - {err}")
        return 1

    exclude_ids = extract_ids(args.exclude) if args.exclude else set()

    if args.next:
        role = args.next
        dev_label = "Dev A (Imran / @imran-1453)" if role == "A" else "Dev B (Suleyman / @Suleyman-k)"
        active_phase, ready, blockers = next_phase_state(tasks, role, exclude=exclude_ids)
        if active_phase is None:
            done_count = sum(1 for t in tasks.values() if t.owner == role and t.status == "Done")
            total_count = sum(1 for t in tasks.values() if t.owner == role)
            print(f"NEXT {role} ({dev_label}): ALL_DONE ({done_count}/{total_count})")
            return 0
        if not ready:
            has_cross_dev = any(
                tasks[d].owner != role for _, deps in blockers for d in deps
            )
            detail = format_wait_detail(tasks, blockers, exclude_ids)
            if has_cross_dev:
                print(
                    f"NEXT {role} ({dev_label}): WAIT "
                    f"(waiting on cross-dev dependency in Faz {active_phase}: {detail})"
                )
            else:
                print(
                    f"NEXT {role} ({dev_label}): WAIT "
                    f"(all Faz {active_phase} tasks in-flight or blocked: {detail})"
                )
            return 0
        rec = ready[0]
        ready_list = ", ".join(f"{t.task_id} (Faz {t.phase})" for t in ready)
        print(f"NEXT {role} ({dev_label}): {rec.task_id} [Faz {rec.phase}]")
        print(f"  Unblocked queue in Faz {active_phase} (per-dev phase order, no global phase lock): {ready_list}")
        return 0

    phase_a, ready_a_recs, _ = next_phase_state(tasks, "A", exclude=exclude_ids)
    phase_b, ready_b_recs, _ = next_phase_state(tasks, "B", exclude=exclude_ids)
    ready_a = [t.task_id for t in ready_a_recs] or ([f"WAIT (Faz {phase_a})"] if phase_a else ["ALL_DONE"])
    ready_b = [t.task_id for t in ready_b_recs] or ([f"WAIT (Faz {phase_b})"] if phase_b else ["ALL_DONE"])
    print("PASS: InkForge Notes task validation succeeded (0 errors)")
    print(f"  - Tasks verified: {len(tasks)}/{len(EXPECTED_IDS)} (Faz 1: 24 [19A/5B], Faz 2: 12 [4A/8B], Faz 3: 7 [1A/6B])")
    print(f"  - Playbook parity: {pb_count}/{len(EXPECTED_IDS)} tasks matched (dependencies + phases + owners)")
    print(f"  - Spec 05..08 parity: {spec_count}/19 Dev B tasks matched")
    print(f"  - Handoff on-screen/connection lines: {handoff_count} newly finished tasks checked")
    print(f"  - DFS cycle check: {len(cycles)} cycles detected")
    print(f"  - Unblocked next (per-dev phase order, no global phase lock): Dev A -> {ready_a} | Dev B -> {ready_b}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
