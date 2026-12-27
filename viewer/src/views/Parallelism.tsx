import { Fragment, useMemo, useState } from 'react';
import { chainName, formatInteger, formatNs, formatPercent, shortName, spanName, type ProfileIndex } from '../model';
import { DATA_EDGE_LABEL, shortType, type DataEdgeKind } from '../model/flow';
import { parseParallelism, type PairClass, type ParallelGroup, type ParallelPair, type Parallelism as ParallelismData, type SharedData } from '../model/parallelism';
import { useProfile } from '../store';
import { Empty, EntityLink, Note, Panel, SourceLocation, StatCard } from '../ui/components';

const CLASS_LABEL: Record<PairClass, string> = {
  independent_observed: 'independent_observed',
  likely_independent: 'likely_independent',
  conflict: 'conflict',
  unknown: 'unknown',
};
const CLASSES: PairClass[] = ['conflict', 'unknown', 'likely_independent', 'independent_observed'];

const dataName = (data: SharedData) => (data.name ? `${data.name}: ${shortType(data.type)}` : shortType(data.type));
const speedup = (value: number) => `×${value.toFixed(2)}`;

/** Why a pair has its class, in the reader's terms. */
function pairReason(index: ProfileIndex, pair: ParallelPair): string {
  if (pair.class === 'conflict') {
    const data = pair.conflicts.map(item => `${dataName(item)} (${(DATA_EDGE_LABEL[item.kind as DataEdgeKind] ?? item.kind).toLowerCase()})`);
    const through = pair.through.map(span => shortName(spanName(index, span)));
    return `${data.join(', ') || 'ordered by other calls'}${through.length ? ` · through ${through.join(', ')}` : ''}`;
  }
  if (pair.class !== 'independent_observed') {
    const reasons = [
      pair.incompleteCases ? `incomplete data flow in ${formatInteger(pair.incompleteCases)} cases, such as a function without flow` : '',
      pair.uncertainCases ? `only a weak or approximate match in ${formatInteger(pair.uncertainCases)}` : '',
      pair.unprovenCases ? `causal evidence missing in ${formatInteger(pair.unprovenCases)}` : '',
    ].filter(Boolean);
    const doubts = reasons.join(' · ') || 'the evidence is incomplete';
    return pair.class === 'likely_independent' ? `no conflict in any case, but ${doubts}` : doubts;
  }
  const common = pair.shared.map(dataName).join(', ');
  return `no conflict in any case${common ? ` · in common: ${common}` : ''}${pair.untracedCases ? ` · untraced input in ${formatInteger(pair.untracedCases)}` : ''}`;
}

function RunTable({ index, data }: { index: ProfileIndex; data: ParallelismData }) {
  return (
    <div className="memory-table-wrap">
      <table className="memory-table parallel-table" aria-label="Work, span and estimates by run">
        <thead>
          <tr>
            <th scope="col">Run</th>
            <th scope="col">Data evidence</th>
            <th scope="col" title="Active time of all calls">T1</th>
            <th scope="col" title="Longest chain of dependent work">T∞</th>
            <th scope="col">T1 / T∞</th>
            {data.cores.map(cores => (
              <th scope="col" key={cores}>
                ≤ {cores} cores
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {data.roots.map(root => (
            <tr key={root.uid}>
              <td>
                {index.roots.has(root.uid) ? (
                  <EntityLink entity={{ kind: 'root', uid: root.uid }} view="timeline" />
                ) : (
                  root.uid
                )}
              </td>
              <td className={root.flowStatus === 'complete' ? 'good' : 'warn'}>{root.flowStatus}</td>
              <td>{formatNs(root.t1Ns)}</td>
              <td>{formatNs(root.tInfNs)}</td>
              <td>{speedup(root.parallelism)}</td>
              {data.cores.map(cores => {
                const estimate = root.byCores.get(cores);
                return (
                  <td key={cores}>
                    {estimate ? (
                      <>
                        {formatNs(estimate.durationNs)} <small>{speedup(estimate.speedup)}</small>
                      </>
                    ) : (
                      '—'
                    )}
                  </td>
                );
              })}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function GroupTable({ index, data }: { index: ProfileIndex; data: ParallelismData }) {
  const known = (group: ParallelGroup) => index.chains.has(group.parentChain);
  return (
    <div className="memory-table-wrap">
      <table className="memory-table parallel-table parallel-groups" aria-label="Groups of sibling calls without an observed conflict">
        <thead>
          <tr>
            <th scope="col">Functions and source</th>
            <th scope="col">Called by</th>
            <th scope="col">Cases</th>
            <th scope="col">In conflict</th>
            <th scope="col" title="Cases of its pairs whose data evidence is incomplete">In doubt</th>
            <th scope="col">Data in common</th>
            <th scope="col">Saving at most</th>
            {data.cores.map(cores => (
              <th scope="col" key={cores}>
                {cores} cores
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {data.groups.map((group, position) => (
            <tr key={position} className={group.candidate ? 'parallel-candidate' : ''}>
              <td>
                {group.candidate && <span className="parallel-badge badge-candidate">{group.doubtfulCases ? 'probable candidate' : 'candidate'}</span>}
                {group.members.map(member => (
                  <div className="parallel-member" key={member.span}>
                    <EntityLink entity={{ kind: 'span', id: member.span }}>{member.name}</EntityLink>
                    <SourceLocation file={member.file} line={member.line} />
                    {member.repeats !== 'single' && (
                      <small>{member.repeats === 'ordered' ? 'its own repeated calls stay in order' : 'its repeated calls showed no conflict either'}</small>
                    )}
                  </div>
                ))}
              </td>
              <td>
                {known(group) ? (
                  <EntityLink entity={{ kind: 'chain', id: group.parentChain }} view="chains">
                    {shortName(group.parent)}
                  </EntityLink>
                ) : (
                  group.parent
                )}
              </td>
              <td>{formatInteger(group.cases)}</td>
              <td>{formatInteger(group.conflictingCases)}</td>
              <td className={group.doubtfulCases ? 'warn' : ''}>
                {group.doubtfulCases ? `${formatInteger(group.doubtfulCases)} of ${formatInteger(group.doubtfulOf)}` : 'none'}
              </td>
              <td className="parallel-data">
                {group.shared.map(dataName).join(', ') || 'none'}
                {group.untracedCases > 0 && <small>untraced input in {formatInteger(group.untracedCases)} cases</small>}
              </td>
              <td>
                <strong>{formatNs(group.savedNs)}</strong>
                <div>
                  <small>{formatPercent(group.rootShare, 1)} of its runs</small>
                </div>
              </td>
              {data.cores.map(cores => (
                <td key={cores}>{group.savedByCores.has(cores) ? formatNs(group.savedByCores.get(cores)!) : '—'}</td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function PairTable({ index, data }: { index: ProfileIndex; data: ParallelismData }) {
  const [only, setOnly] = useState<PairClass | null>(null);
  const counts = useMemo(() => new Map(CLASSES.map(name => [name, data.pairs.filter(pair => pair.class === name).length])), [data]);
  const byParent = useMemo(() => {
    const groups = new Map<number, ParallelPair[]>();
    for (const pair of data.pairs) {
      if (only && pair.class !== only) continue;
      const pairs = groups.get(pair.parentChain);
      if (pairs) pairs.push(pair);
      else groups.set(pair.parentChain, [pair]);
    }
    return [...groups];
  }, [data, only]);
  return (
    <>
      <div className="edge-filter" role="group" aria-label="Pair classes">
        {CLASSES.map(name => (
          <button key={name} className={`edge-toggle pair-${name}`} aria-pressed={only === name} disabled={!counts.get(name)} onClick={() => setOnly(only === name ? null : name)}>
            <i aria-hidden="true" />
            {CLASS_LABEL[name]} <small>{counts.get(name)}</small>
          </button>
        ))}
      </div>
      <div className="memory-table-wrap">
        <table className="memory-table parallel-table parallel-pairs" aria-label="Classification of sibling pairs">
          <thead>
            <tr>
              <th scope="col">Pair</th>
              <th scope="col">Class</th>
              <th scope="col">Cases</th>
              <th scope="col">In conflict</th>
              <th scope="col">Evidence</th>
            </tr>
          </thead>
          <tbody>
            {byParent.map(([parent, pairs]) => (
              <Fragment key={parent}>
                <tr className="parallel-parent">
                  <th scope="colgroup" colSpan={5}>
                    Called by {index.chains.has(parent) ? chainName(index, parent) : `chain #${parent}`}
                  </th>
                </tr>
                {pairs.map(pair => (
                  <tr key={`${pair.first}:${pair.second}`}>
                    <td>
                      <EntityLink entity={{ kind: 'span', id: pair.first }}>{shortName(spanName(index, pair.first))}</EntityLink>
                      {pair.first === pair.second ? (
                        ' with its next call'
                      ) : (
                        <>
                          {' · '}
                          <EntityLink entity={{ kind: 'span', id: pair.second }}>{shortName(spanName(index, pair.second))}</EntityLink>
                        </>
                      )}
                    </td>
                    <td>
                      <span className={`parallel-badge pair-${pair.class}`}>{CLASS_LABEL[pair.class]}</span>
                    </td>
                    <td>{formatInteger(pair.cases)}</td>
                    <td>{formatInteger(pair.conflictingCases)}</td>
                    <td className="parallel-data">{pairReason(index, pair)}</td>
                  </tr>
                ))}
              </Fragment>
            ))}
          </tbody>
        </table>
      </div>
      {data.pairsOmitted > 0 && <Note>{formatInteger(data.pairsOmitted)} more pairs are not in the profile.</Note>}
    </>
  );
}

export function Parallelism({ index }: { index: ProfileIndex }) {
  const setView = useProfile(state => state.setView);
  const data = useMemo(() => parseParallelism(index), [index]);
  if (!data || data.runs.withFlow === 0) {
    return (
      <Panel eyebrow="PARALLELISM" title="No data flow in this profile">
        <Empty>
          {data ? `${data.explanation} ` : ''}Enable the <code>dataflow</code> feature and declare the data of each function with <code>#[trace(flow)]</code>.
          The report can then show which sibling calls had no data conflict, and how much time running them together could save at most.
        </Empty>
      </Panel>
    );
  }
  const candidates = data.groups.filter(group => group.candidate);
  const best = data.groups[0];
  const widest = data.roots.reduce((top, root) => Math.max(top, root.parallelism), 0);
  return (
    <div className="panel-stack">
      <div className="parallel-warning" role="note">
        <strong>Observed independence is not proof.</strong> This profile cannot see {data.blindSpots.join(', ')}. Check the code of a pair before
        running it on two threads, above all one marked probable: a few of its cases lack evidence. Every
        time below is an upper bound: it ignores locks, the allocator, caches and the cost of threads.
      </div>
      <div className="stats-grid">
        <StatCard label="Candidate groups" value={candidates.length} detail="10 or more cases, no conflict, over 5% of the run" accent />
        <StatCard
          label="Largest saving at most"
          value={best ? formatNs(best.savedNs) : '—'}
          detail={best ? `${formatPercent(best.rootShare, 1)} of its runs · all runs summed` : 'No group without conflicts'}
        />
        <StatCard label="Highest T1 / T∞" value={widest ? speedup(widest) : '—'} detail="Speedup bound with unlimited cores" />
        <StatCard
          label="Runs analysed"
          value={`${formatInteger(data.runs.analysed)} of ${formatInteger(data.runs.withFlow)}`}
          detail={data.runs.truncated ? `${formatInteger(data.runs.truncated)} truncated by the recording limit` : 'No run was truncated'}
          tone={data.runs.truncated ? 'warn' : undefined}
        />
      </div>
      <Panel eyebrow="SIBLING CALLS" title="Groups without an observed conflict" aside="Largest possible saving first · savings are summed over runs">
        {data.groups.length ? <GroupTable index={index} data={data} /> : <Empty>No group of sibling calls ran without a conflict and with enough evidence.</Empty>}
        {data.groupsOmitted > 0 && <Note>{formatInteger(data.groupsOmitted)} smaller groups are not in the profile.</Note>}
      </Panel>
      <Panel
        eyebrow="WORK AND SPAN"
        title="How much each run could gain at most"
        aside={
          <button className="graph-button" onClick={() => setView('dependencies')}>
            Open data edges →
          </button>
        }
      >
        {data.roots.length ? <RunTable index={index} data={data} /> : <Empty>No run had enough evidence for an estimate.</Empty>}
        {data.rootsOmitted > 0 && <Note>{formatInteger(data.rootsOmitted)} more runs are not in the profile.</Note>}
        <Note>
          T1 is the active time of all calls, T∞ the longest chain of dependent work. The core estimates come from a list scheduler over the recorded
          segments. Where the data evidence is not complete, calls with incomplete evidence keep their observed order.
        </Note>
      </Panel>
      <Panel eyebrow="ALL SIBLING PAIRS" title="Classification and evidence" aside={`${data.pairs.length} pairs`}>
        {data.pairs.length ? <PairTable index={index} data={data} /> : <Empty>No caller had two traced children.</Empty>}
      </Panel>
      <Panel eyebrow="METHOD" title="What this analysis covers">
        <Empty>{data.explanation}</Empty>
      </Panel>
    </div>
  );
}
