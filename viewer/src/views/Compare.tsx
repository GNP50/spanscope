import { useMemo, useState } from 'react';
import { asNumber, formatBytes, formatInteger, formatNs, type ProfileIndex } from '../model';
import { compareProfiles, relativeDelta, type RoutineMeasurement } from '../model/comparison';
import type { RepeatedTime, Repetitions, Spread, Verdict } from '../model/repetitions';
import { EntityLink, Note, Panel, StatCard } from '../ui/components';

function formatDelta(baseline: bigint, candidate: bigint): { text: string; kind: string } {
  const delta = relativeDelta(baseline, candidate);
  if (delta === null) return { text: 'new', kind: 'worse' };
  if (delta === 0) return { text: '0.0%', kind: 'neutral' };
  const percent = delta * 100;
  return { text: `${percent > 0 ? '+' : ''}${percent.toFixed(1)}%`, kind: percent > 0 ? 'worse' : 'better' };
}

function Metric({
  baseline,
  candidate,
  field,
  format,
}: {
  baseline: RoutineMeasurement | null;
  candidate: RoutineMeasurement | null;
  field: 'selfNs' | 'meanNs' | 'p99Ns' | 'calls' | 'allocBytes';
  format: (value: bigint) => string;
}) {
  // A routine that one side does not have counts as 0 there; `null` is a number nobody knows.
  const before = baseline ? baseline[field] : 0n;
  const after = candidate ? candidate[field] : 0n;
  const delta = before === null || after === null ? null : formatDelta(before, after);
  const show = (value: bigint | null) => (value === null ? '—' : format(value));
  return (
    <span className="compare-metric">
      <span>
        {show(before)} → {show(after)}
      </span>
      {delta && <strong className={delta.kind}>{delta.text}</strong>}
    </span>
  );
}

const VERDICT: Record<Verdict, { text: string; kind: string }> = {
  lower: { text: 'lower', kind: 'better' },
  higher: { text: 'higher', kind: 'worse' },
  noise: { text: 'within the noise', kind: 'neutral' },
  unknown: { text: 'too few recordings', kind: 'neutral' },
};

function SpreadCell({ value }: { value: Spread }) {
  return (
    <td>
      {formatNs(value.medianNs)}
      <div>
        <small>
          {formatNs(value.minNs)} – {formatNs(value.maxNs)}
        </small>
      </div>
    </td>
  );
}

function RepeatedRow({ name, time }: { name: string; time: RepeatedTime }) {
  const verdict = VERDICT[time.verdict];
  return (
    <tr>
      <td>
        <strong>{name}</strong>
      </td>
      <SpreadCell value={time.baseline} />
      <SpreadCell value={time.candidate} />
      <td>{formatDelta(BigInt(time.baseline.medianNs), BigInt(time.candidate.medianNs)).text}</td>
      <td>
        <span className={verdict.kind}>{verdict.text}</span>
      </td>
    </tr>
  );
}

function RepetitionsPanel({ repetitions }: { repetitions: Repetitions }) {
  const [all, setAll] = useState(false);
  const { baseline, candidate, minRecordings, routines, wall } = repetitions;
  return (
    <Panel eyebrow="REPEATED RECORDINGS" title="Is the difference larger than the noise?" aside={`${baseline} of the baseline · ${candidate} of the candidate`}>
      <div className="memory-table-wrap">
        <table className="memory-table" aria-label="Repeated recordings">
          <thead>
            <tr>
              <th scope="col">Time</th>
              <th scope="col">Baseline, median</th>
              <th scope="col">Candidate, median</th>
              <th scope="col">Change</th>
              <th scope="col">Difference</th>
            </tr>
          </thead>
          <tbody>
            <RepeatedRow name="Elapsed, all runs" time={wall} />
            {(all ? routines : routines.slice(0, 10)).map(routine => (
              <RepeatedRow key={`${routine.name}\u0000${routine.file}`} name={`${routine.name}, self`} time={routine} />
            ))}
          </tbody>
        </table>
      </div>
      {routines.length > 10 && (
        <button className="graph-button costs-more" aria-expanded={all} onClick={() => setAll(!all)}>
          {all ? 'Show the largest changes' : `Show all ${routines.length} routines`}
        </button>
      )}
      <Note>
        Below each median are the lowest and highest recording. “Within the noise” means that equal programs would differ this much in more than 1 of 100
        comparisons. It takes at least {minRecordings} recordings of each version, best taken in turns. The rest of this page shows the recording with the
        median elapsed time of each version.
      </Note>
    </Panel>
  );
}

export function Compare({
  baseline,
  candidate,
  baselineName,
  candidateName,
  repetitions,
  onOpenBaseline,
}: {
  baseline: ProfileIndex | null;
  candidate: ProfileIndex;
  baselineName: string;
  candidateName: string;
  repetitions: Repetitions | null;
  onOpenBaseline: () => void;
}) {
  const [query, setQuery] = useState('');
  const comparison = useMemo(() => (baseline ? compareProfiles(baseline, candidate) : null), [baseline, candidate]);
  // Candidate routines by name and file, so rows can open the routine view.
  const candidateSpans = useMemo(() => {
    const map = new Map<string, number>();
    for (const span of candidate.profile.spans) map.set(`${span.name}\u0000${span.file}`, asNumber(span.id));
    return map;
  }, [candidate]);
  const needle = query.trim().toLowerCase();
  const rows = useMemo(
    () => comparison?.rows.filter(row => row.name.toLowerCase().includes(needle) || row.file.toLowerCase().includes(needle)).slice(0, 500) ?? [],
    [comparison, needle],
  );
  if (!baseline || !comparison) {
    return (
      <section className="panel compare-empty">
        <div className="eyebrow">PROFILE DIFF</div>
        <h2>Choose a baseline</h2>
        <p>Load an earlier spanscope profile. The current profile remains the candidate, and all comparison work stays in this browser.</p>
        <button className="primary-button" onClick={onOpenBaseline}>
          ↥ &nbsp; Open baseline <span>JSON or GZIP</span>
        </button>
      </section>
    );
  }
  const totalDelta = formatDelta(comparison.baselineSelfNs, comparison.candidateSelfNs);
  const hasRuns = comparison.baselineRuns > 0 && comparison.candidateRuns > 0;
  const wallDelta = formatDelta(comparison.baselineWallNs, comparison.candidateWallNs);
  return (
    <div className="panel-stack">
      <section className="compare-files">
        <div>
          <small>BASELINE</small>
          <strong>{baselineName}</strong>
          <span>{baseline.profile.meta.git_sha ?? baseline.profile.meta.started_at}</span>
        </div>
        <b>→</b>
        <div>
          <small>CANDIDATE</small>
          <strong>{candidateName}</strong>
          <span>{candidate.profile.meta.git_sha ?? candidate.profile.meta.started_at}</span>
        </div>
        <button className="outline-button" onClick={onOpenBaseline}>
          Replace baseline
        </button>
      </section>
      {comparison.warnings.map(warning => (
        <div className="compare-warning" key={warning}>
          {warning}
        </div>
      ))}
      <div className="stats-grid compare-stats">
        <StatCard
          label="Elapsed time of all runs"
          value={hasRuns ? `${formatNs(comparison.baselineWallNs)} → ${formatNs(comparison.candidateWallNs)}` : '—'}
          detail={hasRuns ? wallDelta.text : 'A profile has no retained run'}
          tone={hasRuns ? `delta-${wallDelta.kind}` : undefined}
          accent
        />
        <StatCard
          label="Active self time, threads summed"
          value={`${formatNs(comparison.baselineSelfNs)} → ${formatNs(comparison.candidateSelfNs)}`}
          detail={totalDelta.text}
          tone={`delta-${totalDelta.kind}`}
        />
        <StatCard label="Observed calls" value={formatInteger(comparison.candidateCalls)} detail={`Baseline ${formatInteger(comparison.baselineCalls)}`} />
        <StatCard label="Potential regressions" value={comparison.regressions} detail="Self time increased by at least 5%" />
        <StatCard label="Routine changes" value={`+${comparison.added} / −${comparison.removed}`} detail={`${comparison.improvements} potential improvements`} />
      </div>
      {repetitions && <RepetitionsPanel repetitions={repetitions} />}
      <Panel eyebrow="ROUTINE DELTAS" title="Baseline → candidate" aside="Sorted by self-time regression" className="compare-panel">
        <div className="invocation-controls">
          <input aria-label="Search comparison" placeholder="Search routine or source file…" value={query} onChange={event => setQuery(event.target.value)} />
        </div>
        <div className="compare-table-head">
          <span>Routine</span>
          <span>Self active</span>
          <span>Mean call</span>
          <span>P99 wall</span>
          <span>Calls</span>
          <span>Allocated</span>
        </div>
        <div className="compare-rows">
          {rows.map(row => {
            const spanId = candidateSpans.get(row.key);
            return (
              <div className="compare-row" key={row.key}>
                <span className="compare-routine">
                  {spanId !== undefined ? (
                    <EntityLink entity={{ kind: 'span', id: spanId }} className="compare-link">
                      {row.name}
                    </EntityLink>
                  ) : (
                    <strong>{row.name}</strong>
                  )}
                  <small>
                    {row.file}:{row.line}
                  </small>
                  {!row.baseline && <em>NEW</em>}
                  {!row.candidate && <em>REMOVED</em>}
                </span>
                <Metric baseline={row.baseline} candidate={row.candidate} field="selfNs" format={formatNs} />
                <Metric baseline={row.baseline} candidate={row.candidate} field="meanNs" format={formatNs} />
                <Metric baseline={row.baseline} candidate={row.candidate} field="p99Ns" format={formatNs} />
                <Metric baseline={row.baseline} candidate={row.candidate} field="calls" format={formatInteger} />
                <Metric baseline={row.baseline} candidate={row.candidate} field="allocBytes" format={formatBytes} />
              </div>
            );
          })}
        </div>
        {rows.length === 0 && <div className="no-results">No routines match this filter.</div>}
        <Note>
          Elapsed time counts the moments when at least one run was active, so it shows what running on several threads gained; self times add up over
          threads and do not. Mean call and P99 are durations of one call with its callees. Routine identity uses the fully qualified name and source file. P99 is reconstructed from mergeable histogram buckets. Aggregate deltas are
          observed values and are not rescaled for sampling. Routine names open the candidate's routine view.
        </Note>
      </Panel>
    </div>
  );
}
