#!/usr/bin/env python3
"""Check generated schema drift, fixtures, and cross-record draft invariants."""
import copy
import json
from pathlib import Path
import subprocess
import sys
import uuid

from jsonschema import Draft7Validator

ROOT = Path(__file__).resolve().parents[1]
SCHEMA = ROOT / "schema" / "profile-v1.schema.json"


def require(condition, message):
    if not condition:
        raise ValueError(message)


def keyed(records, field):
    result = {record[field]: record for record in records}
    require(len(result) == len(records), f"duplicate {field}")
    return result


def validate_relations(profile):
    """Semantic checks complement schema validation; not a production reader yet."""
    spans = keyed(profile["spans"], "id")
    chains = keyed(profile["chains"], "id")
    roots = keyed(profile["roots"], "uid")
    threads = keyed(profile["threads"], "id")
    require(profile["meta"]["threads"] == len(threads), "thread count mismatch")
    capture = profile["meta"]["capture"]
    require(set(capture["pending_threads"]) <= threads.keys(), "missing pending thread")
    require(not capture["snapshot_complete"] or not capture["pending_threads"], "complete snapshot has pending threads")
    for chain in chains.values():
        require(set(chain["path"]) <= spans.keys(), "chain references missing span")
        require(chain["min_ns"] <= chain["mean_ns"] <= chain["max_ns"], "invalid duration range")
        require(chain["min_ns"] <= chain["p50_ns"] <= chain["p90_ns"] <= chain["p99_ns"] <= chain["max_ns"], "invalid quantile range")
        require(chain["self_ns"] <= chain["active_ns"] <= chain["total_ns"], "invalid active/self duration")
        require(chain["cancelled"] <= chain["count"], "too many cancellations")
        require(chain["self_time_kind"] != "unavailable" or chain["self_ns"] == 0, "unavailable exclusive time is nonzero")
        buckets = chain["histogram"]["buckets"]
        require(sum(bucket["count"] for bucket in buckets) == chain["count"], "histogram count mismatch")
        boundaries = [bucket["upper_ns"] for bucket in buckets]
        require(boundaries == sorted(set(boundaries)), "unordered histogram boundaries")
        memory = chain.get("memory")
        require(memory is None or profile["meta"]["capture"].get("heap_tracked", False), "memory without heap tracking")
        if memory is not None:
            require(memory["incl_alloc_bytes"] >= chain["alloc_bytes"], "inclusive allocation below direct")
            require(memory["incl_freed_bytes"] >= memory["freed_bytes"], "inclusive frees below direct")
            require(memory["net_bytes_min"] <= memory["net_bytes_max"], "invalid net range")
            require(memory["peak_bytes_max"] <= memory["incl_alloc_bytes"], "peak exceeds inclusive allocation")
            require(memory["peak_bytes_sum"] <= memory["peak_bytes_max"] * chain["count"], "peak sum exceeds max")
            require(memory["peak_p50_bytes"] <= memory["peak_p90_bytes"] <= memory["peak_p99_bytes"] <= memory["peak_bytes_max"], "invalid peak quantiles")
            require(memory["retaining_calls"] <= chain["count"], "too many retaining calls")
            peaks = memory["peak_histogram"]
            require(sum(bucket["count"] for bucket in peaks) == chain["count"], "peak histogram count mismatch")
            upper = [bucket["upper_bytes"] for bucket in peaks]
            require(upper == sorted(set(upper)), "unordered peak histogram boundaries")
    nodes = keyed(profile["graph"]["nodes"], "span")
    expected_nodes = {}
    expected_edges = {}
    for chain in chains.values():
        node = expected_nodes.setdefault(chain["path"][-1], {"total_ns": 0, "self_ns": 0, "calls": 0})
        for target, source in (("total_ns", "total_ns"), ("self_ns", "self_ns"), ("calls", "count")):
            node[target] += chain[source]
        if len(chain["path"]) > 1:
            edge = expected_edges.setdefault(tuple(chain["path"][-2:]), {"calls": 0, "total_ns": 0})
            edge["calls"] += chain["count"]
            edge["total_ns"] += chain["total_ns"]
    require(set(nodes) == set(expected_nodes), "graph node coverage mismatch")
    for span, stats in expected_nodes.items():
        require(all(nodes[span][key] == value for key, value in stats.items()), "graph node totals mismatch")
    edges = {(edge["from"], edge["to"]): edge for edge in profile["graph"]["edges"]}
    require(len(edges) == len(profile["graph"]["edges"]), "duplicate graph edge")
    require(set(edges) == set(expected_edges), "graph edge coverage mismatch")
    for identity, stats in expected_edges.items():
        require(all(edges[identity][key] == value for key, value in stats.items()), "graph edge totals mismatch")
    for root in roots.values():
        uuid.UUID(root["uid"])
        require(root["span"] in spans and root["thread"] in threads, "invalid root identity")
        ids = [delta[0] for delta in root["chains"]]
        require(len(set(ids)) == len(ids), "duplicate root chain")
        for chain_id, count, total in root["chains"]:
            require(chain_id in chains, "missing root chain")
            require(count <= chains[chain_id]["count"] and total <= chains[chain_id]["total_ns"], "root exceeds global observations")
        require(set(map(int, root["chain_self_ns"])) == set(ids), "root self-time coverage mismatch")
        for chain_id, _, total in root["chains"]:
            require(root["chain_self_ns"][str(chain_id)] <= total, "root self time exceeds wall duration")
        execution = root["execution"]
        events = keyed(execution["invocations"], "id")
        segments = keyed(execution["segments"], "id")
        require(execution["status"] != "not_captured" or (not events and not segments and not execution["dependencies"]), "uncaptured evidence has events")
        for event in events.values():
            require(event["chain"] in chains and event["thread"] in threads, "invalid invocation reference")
            require(event["parent"] is None or event["parent"] in events, "missing invocation parent")
            require(event["parent"] != event["id"], "self-parent invocation")
            require(root["t_start_ns"] <= event["t_start_ns"] <= event["t_end_ns"] <= root["t_start_ns"] + root["duration_ns"], "invalid invocation interval")
        per_thread = {}
        for segment in segments.values():
            require(segment["invocation"] in events and segment["thread"] in threads, "invalid segment reference")
            event = events[segment["invocation"]]
            require(event["t_start_ns"] <= segment["t_start_ns"] <= segment["t_end_ns"] <= event["t_end_ns"], "invalid segment interval")
            per_thread.setdefault(segment["thread"], []).append((segment["t_start_ns"], segment["t_end_ns"]))
        for intervals in per_thread.values():
            intervals.sort()
            require(all(a[1] <= b[0] for a, b in zip(intervals, intervals[1:])), "overlapping exclusive segments")
        successors = {identity: [] for identity in segments}
        degrees = dict.fromkeys(segments, 0)
        for dependency in execution["dependencies"]:
            source, target = dependency["from"], dependency["to"]
            require(source in segments and target in segments, "missing dependency endpoint")
            require(segments[source]["t_end_ns"] <= segments[target]["t_start_ns"], "causality moves backwards")
            successors[source].append(target)
            degrees[target] += 1
        ready = [identity for identity, degree in degrees.items() if degree == 0]
        visited = 0
        while ready:
            identity = ready.pop()
            visited += 1
            for target in successors[identity]:
                degrees[target] -= 1
                if degrees[target] == 0:
                    ready.append(target)
        require(visited == len(segments), "causal segments contain a cycle")
    objects = profile.get("objects")
    if objects is not None:
        types = keyed(objects["types"], "id")
        instances = keyed(objects["instances"], "id")
        identities = [(instance["type_id"], instance["key"]) for instance in instances.values()]
        require(len(set(identities)) == len(identities), "duplicate instance identity")
        for instance in instances.values():
            require(instance["type_id"] in types, "instance references missing type")
            for relation in ("parent", "cloned_from", "replaced_by"):
                require(instance[relation] is None or instance[relation] in instances, f"missing {relation} instance")
            for calls in instance["calls"]:
                require(calls["span"] in spans, "instance calls reference missing span")
                require(calls["changed_calls"] <= calls["calls"] or calls["calls"] == 0, "more changed calls than calls")
            versions = [version["version"] for version in instance["history"]]
            require(versions == sorted(set(versions)) and all(v <= instance["versions"] for v in versions), "invalid version history")
            require(len(versions) <= objects["capture"]["history_limit"], "history exceeds limit")
            for version in instance["history"]:
                require(version["span"] in spans, "version references missing span")
        require(len(instances) <= objects["capture"]["max_instances"], "instances exceed limit")
        for record in objects["fields"] + objects["sites"]:
            require(record["span"] in spans and record["type_id"] in types, "object counter references missing span or type")
    memo = profile.get("memo")
    if memo is not None:
        names = [function["name"] for function in memo["functions"]]
        require(names == sorted(names), "memo functions not sorted by name")
        for function in memo["functions"]:
            require(function["inserts"] <= function["misses"], "more memo inserts than misses")
            require(function["entries"] <= function["inserts"], "more memo entries than inserts")
            require(function["verify_failures"] <= function["hits"], "more verify failures than hits")
        probe_spans = [probe["span"] for probe in memo["probes"]]
        require(probe_spans == sorted(set(probe_spans)), "memo probes not unique and sorted by span")
        for probe in memo["probes"]:
            require(probe["span"] in spans, "memo probe references missing span")
            require(probe["repeated_calls"] == probe["calls"] - probe["untracked_calls"] - probe["distinct_args"],
                    "memo probe call counts do not add up")
            require(probe["repeated_ns"] <= probe["total_ns"] and probe["self_ns"] <= probe["total_ns"],
                    "memo probe repeated time exceeds total")
            require(probe["repeated_self_ns"] <= probe["self_ns"], "memo probe repeated self time exceeds self")
            require(probe["inconsistent_args"] <= probe["distinct_args"]
                    and probe["inconsistent_calls"] <= probe["repeated_calls"], "invalid memo inconsistency counts")
            require(probe["results_checked"] or probe["inconsistent_calls"] == 0,
                    "memo inconsistency without result fingerprints")
    for root in roots.values():
        validate_flow(root["execution"])
    validate_parallelism(profile)
    for insight in profile["analysis"]["insights"]:
        evidence = insight["evidence"]
        require(set(evidence["spans"]) <= spans.keys(), "invalid insight span")
        require(set(evidence["chains"]) <= chains.keys(), "invalid insight chain")
        require(set(evidence["roots"]) <= roots.keys(), "invalid insight root")


def validate_flow(execution):
    """Declared data accesses must refer to the root's own records."""
    flow = execution.get("flow")
    if flow is None:
        return
    invocations = keyed(execution["invocations"], "id")
    values = keyed(flow["values"], "id")
    require(list(values) == list(range(len(values))), "data value IDs are not positions")
    parents = {key: record["parent"] for key, record in invocations.items()}

    def ancestors(key):
        while key is not None:
            yield key
            key = parents.get(key)

    for value in values.values():
        named = value["identity"] in ("address", "unidentified")
        require(not named or value.get("weak", False), "unproven identity is not weak")
    for access in flow["accesses"]:
        require(access["invocation"] in invocations, "data access references missing invocation")
        require(access["value"] in values, "data access references missing value")
        is_object = values[access["value"]]["identity"] == "object"
        require(("version" in access) == is_object, "only objects have versions")
    for edge in flow["dependencies"]:
        require({edge["from"], edge["to"]} <= invocations.keys(), "data dependency references missing invocation")
        require(edge["value"] in values, "data dependency references missing value")
        require(edge["from"] not in ancestors(edge["to"]) and edge["to"] not in ancestors(edge["from"]),
                "data dependency between a call and its caller")
        require(edge.get("weak", False) == values[edge["value"]].get("weak", False),
                "data dependency hides a weak value")
    if flow["status"] == "complete":
        outer = [record for record in invocations.values() if record["parent"] is not None]
        require(all(record.get("flow_complete") for record in outer), "complete data flow with undeclared calls")


def validate_parallelism(profile):
    """The parallelism section claims no more than its own counters support."""
    section = profile["analysis"]["sections"].get("parallelism")
    if section is None:
        return
    data = section["data"]
    spans = keyed(profile["spans"], "id")
    chains = {chain["id"] for chain in profile["chains"]}
    uids = {root["uid"] for root in profile["roots"]}
    require(data["upper_bound"] is True and data["blind_spots"], "estimates without their limits")
    for root in data["roots"]:
        require(root["uid"] in uids, "schedule of a missing root")
        durations = [estimate["duration_ns"] for estimate in root["by_cores"]]
        require([estimate["cores"] for estimate in root["by_cores"]] == data["cores"], "unexpected core counts")
        require(all(root["t_inf_ns"] <= duration <= root["t1_ns"] for duration in durations), "estimate outside its bounds")
    doubts = ("uncertain_cases", "incomplete_cases", "unproven_cases")
    for pair in data["pairs"]:
        require({pair["first"], pair["second"], *pair["through"]} <= spans.keys(), "pair of missing spans")
        require(pair["parent_chain"] in chains, "pair under a missing chain")
        if pair["conflicting_cases"]:
            expected = "conflict"
            require(pair["conflicts"], "conflict without its data")
        else:
            doubtful = min(sum(pair[field] for field in doubts), pair["cases"])
            likely = pair["cases"] >= 10 and doubtful <= 0.05 * pair["cases"]
            expected = "independent_observed" if not doubtful else "likely_independent" if likely else "unknown"
        require(pair["class"] == expected, "class does not follow from the evidence")
        require(pair["conflicting_cases"] <= pair["cases"], "more conflicts than cases")
    for group in data["groups"]:
        for member in group["members"]:
            span = spans[member["span"]]
            require((member["name"], member["file"], member["line"]) == (span["name"], span["file"], span["line"]), "wrong member location")
        expected = "likely_independent" if group["doubtful_cases"] else "independent_observed"
        require(group["class"] == expected, "group hides doubtful cases")
        require(group["candidate"] == (group["cases"] >= 10 and group["root_share"] > 0.05), "wrong candidate flag")
    for insight in profile["analysis"]["insights"]:
        if insight["kind"] == "parallel.candidate":
            require(insight["data"] in data["groups"] and insight["data"]["candidate"], "insight without a candidate group")


def main():
    generated = subprocess.check_output([
        "cargo", "run", "--quiet", "--locked", "-p", "spanscope",
        "--no-default-features", "--features", "schema", "--example", "schema",
    ], cwd=ROOT)
    if "--write" in sys.argv:
        SCHEMA.parent.mkdir(exist_ok=True)
        SCHEMA.write_bytes(generated)
    require(SCHEMA.read_bytes() == generated, "schema drift: run python3 scripts/check_contract.py --write")
    schema = json.loads(generated)
    Draft7Validator.check_schema(schema)
    validator = Draft7Validator(schema)
    fixtures = sorted((ROOT / "spanscope" / "tests" / "fixtures").glob("*.json"))
    fixtures.extend(sorted((ROOT / "viewer" / "fixtures").glob("*.json")))
    for fixture in fixtures:
        profile = json.loads(fixture.read_text())
        validator.validate(profile)
        validate_relations(profile)
        print(f"valid: {fixture.name}")

    original = json.loads((ROOT / "spanscope/tests/fixtures/nested.json").read_text())
    mutations = [
        ("unsupported version", lambda p: p.update(schema_version=2)),
        ("negative duration", lambda p: p["meta"].update(duration_ns=-1)),
        ("invalid sample rate", lambda p: p["meta"]["capture"].update(sample_rate=1.5)),
        ("dangling span", lambda p: p["chains"][0].update(path=[999])),
        ("duplicate ID", lambda p: p["spans"][1].update(id=0)),
        ("wrong histogram count", lambda p: p["chains"][0]["histogram"]["buckets"][0].update(count=2)),
        ("wrong graph total", lambda p: p["graph"]["nodes"][0].update(total_ns=1)),
        ("pending complete snapshot", lambda p: p["meta"]["capture"].update(pending_threads=[0])),
        ("missing root chain", lambda p: p["roots"][0].update(chains=[[999, 1, 1]])),
        ("invalid root UUID", lambda p: p["roots"][0].update(uid="invalid")),
    ]
    flow_fixture = json.loads((ROOT / "viewer/fixtures/example.json").read_text())
    execution = flow_fixture["roots"][0]["execution"]
    caller, callee = execution["invocations"][0], execution["invocations"][1]
    callee.update(parent=caller["id"], flow_complete=True)
    sibling = {**callee, "id": 99}
    execution["invocations"] = [caller, callee, sibling]
    execution["flow"] = {
        "status": "complete",
        "values": [{"id": 0, "identity": "fingerprint", "label": "Vec<u64>", "bytes": 64}],
        "accesses": [
            {"invocation": callee["id"], "name": "result", "mode": "write", "value": 0},
            {"invocation": 99, "name": "input", "mode": "read", "value": 0},
        ],
        "dependencies": [
            {"from": callee["id"], "to": 99, "kind": "read_after_write", "value": 0},
        ],
    }
    validator.validate(flow_fixture)
    validate_flow(execution)
    flow_mutations = [
        ("data dependency on its caller", lambda e: e["flow"]["dependencies"][0].update({"from": caller["id"]})),
        ("data access without value", lambda e: e["flow"]["accesses"][0].update(value=7)),
        ("version of a fingerprint", lambda e: e["flow"]["accesses"][0].update(version=1)),
        ("strong address", lambda e: e["flow"]["values"][0].update(identity="address")),
        ("hidden weak value", lambda e: e["flow"]["values"][0].update(weak=True)),
        ("undeclared call in complete flow", lambda e: e["invocations"][2].pop("flow_complete")),
        ("unknown access mode", lambda e: e["flow"]["accesses"][0].update(mode="both")),
    ]
    for name, mutate in flow_mutations:
        invalid = copy.deepcopy(flow_fixture)
        mutate(invalid["roots"][0]["execution"])
        try:
            validator.validate(invalid)
            validate_flow(invalid["roots"][0]["execution"])
        except (ValueError, __import__("jsonschema").ValidationError):
            print(f"rejected: {name}")
        else:
            raise AssertionError(f"invalid fixture accepted: {name}")
    parallel_fixture = json.loads((ROOT / "viewer/fixtures/parallel.json").read_text())
    section = lambda p: p["analysis"]["sections"]["parallelism"]["data"]
    pair_of = lambda p, kind: next(pair for pair in section(p)["pairs"] if pair["class"] == kind)
    parallel_mutations = [
        ("unknown pair called independent", lambda p: pair_of(p, "unknown").update({"class": "independent_observed"})),
        ("hidden doubtful cases", lambda p: section(p)["groups"][0].update(doubtful_cases=1)),
        ("conflict without data", lambda p: pair_of(p, "conflict").update(conflicts=[])),
        ("schedule beyond the critical path", lambda p: section(p)["roots"][0]["by_cores"][0].update(duration_ns=1)),
        ("candidate with few cases", lambda p: section(p)["groups"][0].update(cases=9)),
        ("estimates without limits", lambda p: section(p).update(blind_spots=[])),
    ]
    for name, mutate in parallel_mutations:
        invalid = copy.deepcopy(parallel_fixture)
        mutate(invalid)
        try:
            validator.validate(invalid)
            validate_relations(invalid)
        except (ValueError, __import__("jsonschema").ValidationError):
            print(f"rejected: {name}")
        else:
            raise AssertionError(f"invalid fixture accepted: {name}")
    memory_fixture = json.loads((ROOT / "viewer/fixtures/memory.json").read_text())
    memory_mutations = [
        ("memory without heap tracking", lambda p: p["meta"]["capture"].update(heap_tracked=False)),
        ("peak above allocation", lambda p: p["chains"][0]["memory"].update(peak_bytes_max=p["chains"][0]["memory"]["incl_alloc_bytes"] + 1)),
        ("wrong peak histogram count", lambda p: p["chains"][0]["memory"]["peak_histogram"][0].update(count=10**6)),
    ]
    for name, mutate in memory_mutations:
        invalid = copy.deepcopy(memory_fixture)
        mutate(invalid)
        try:
            validator.validate(invalid)
            validate_relations(invalid)
        except (ValueError, __import__("jsonschema").ValidationError):
            print(f"rejected: {name}")
        else:
            raise AssertionError(f"invalid fixture accepted: {name}")
    memo_fixture = json.loads((ROOT / "spanscope/tests/fixtures/memo.json").read_text())
    memo_mutations = [
        ("memo probe dangling span", lambda p: p["memo"]["probes"][0].update(span=999)),
        ("memo probe counts", lambda p: p["memo"]["probes"][0].update(repeated_calls=29)),
        ("memo inserts above misses", lambda p: p["memo"]["functions"][0].update(inserts=11)),
        ("memo unchecked inconsistency", lambda p: p["memo"]["probes"][0].update(results_checked=False, inconsistent_args=1, inconsistent_calls=1)),
        ("memo negative counter", lambda p: p["memo"]["functions"][0].update(hits=-1)),
    ]
    for name, mutate in memo_mutations:
        invalid = copy.deepcopy(memo_fixture)
        mutate(invalid)
        try:
            validator.validate(invalid)
            validate_relations(invalid)
        except (ValueError, __import__("jsonschema").ValidationError):
            print(f"rejected: {name}")
        else:
            raise AssertionError(f"invalid fixture accepted: {name}")
    for name, mutate in mutations:
        invalid = copy.deepcopy(original)
        mutate(invalid)
        try:
            validator.validate(invalid)
            validate_relations(invalid)
        except (ValueError, __import__("jsonschema").ValidationError):
            print(f"rejected: {name}")
        else:
            raise AssertionError(f"invalid fixture accepted: {name}")


if __name__ == "__main__":
    main()
