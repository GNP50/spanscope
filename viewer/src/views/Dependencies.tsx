import { useMemo, useState } from 'react';
import { asNumber, byBigIntDesc, chainName, formatInteger, formatNs, rootName, scopeLabel, shortName, spanName, type ProfileIndex } from '../model';
import { DATA_EDGE_KINDS, DATA_EDGE_LABEL, edgeEvidence, isWeak, summarizeDataFlow, type DataEdgeKind } from '../model/flow';
import { summarizeRoutines } from '../model/routines';
import { GraphView } from '../graph/GraphView';
import { dependencyModel, entityKey } from '../graph/models';
import { useProfile } from '../store';
import { Empty, Note, Panel } from '../ui/components';
import { useThemeColors } from '../ui/theme';

type EdgeType = 'call' | DataEdgeKind;
const EDGE_TYPES: { type: EdgeType; label: string }[] = [{ type: 'call', label: 'Calls' }, ...DATA_EDGE_KINDS.map(type => ({ type, label: DATA_EDGE_LABEL[type] }))];

/** Rows rendered per list; larger profiles say how many more there are. */
const LIST_LIMIT = 500;

export function Dependencies({ index }: { index: ProfileIndex }) {
  const rootUid = useProfile(state => state.rootUid);
  const spanId = useProfile(state => state.spanId);
  const navigate = useProfile(state => state.navigate);
  const colors = useThemeColors();
  const routines = useMemo(() => (rootUid ? summarizeRoutines(index, rootUid) : index.routines), [index, rootUid]);
  const flow = useMemo(() => summarizeDataFlow(index, rootUid), [index, rootUid]);
  const [hidden, setHidden] = useState<ReadonlySet<EdgeType>>(new Set());
  const [weak, setWeak] = useState(false);
  const toggle = (type: EdgeType) =>
    setHidden(current => {
      const next = new Set(current);
      if (!next.delete(type)) next.add(type);
      return next;
    });
  const dataEdges = useMemo(() => flow.edges.filter(edge => !hidden.has(edge.kind) && (weak || !isWeak(edge))), [flow, hidden, weak]);
  const model = useMemo(() => dependencyModel(index, routines, flow.edges, { calls: !hidden.has('call'), data: dataEdges }), [index, routines, flow, dataEdges, hidden]);
  const selected = useMemo(() => {
    const node = spanId === null ? undefined : model.lookup.get(entityKey({ kind: 'span', id: spanId }));
    return new Set(node === undefined ? [] : [node]);
  }, [model, spanId]);
  const edges = useMemo(
    () =>
      routines
        .flatMap(row => row.callers.map(caller => ({ from: caller.spanId, to: row.spanId, calls: caller.calls, inclusiveWallNs: caller.inclusiveWallNs })))
        .sort((a, b) => byBigIntDesc(a.calls, b.calls)),
    [routines],
  );
  const selectedRoot = rootUid ? index.roots.get(rootUid) : null;
  const describeSegment = useMemo(() => {
    const invocations = new Map(selectedRoot?.execution.segments.map(segment => [asNumber(segment.id), asNumber(segment.invocation)]) ?? []);
    const chains = new Map(selectedRoot?.execution.invocations.map(item => [asNumber(item.id), asNumber(item.chain)]) ?? []);
    return (segment: number | bigint) => {
      const chain = chains.get(invocations.get(asNumber(segment)) ?? -1);
      return chain === undefined ? `segment #${formatInteger(segment)}` : `${shortName(chainName(index, chain))} (#${formatInteger(segment)})`;
    };
  }, [index, selectedRoot]);
  const count = (type: EdgeType) => (type === 'call' ? edges.length : flow.edges.filter(edge => edge.kind === type && (weak || !isWeak(edge))).length);
  const weakCount = flow.edges.filter(isWeak).length;
  return (
    <div className="panel-stack">
      <Panel
        eyebrow={`CALL DEPENDENCIES · ${scopeLabel(index, rootUid)}`}
        title="Who calls whom, and who needs whose data"
        aside="Scroll to zoom · drag to pan · click a node to select it"
        className="graph-panel"
      >
        <div className="edge-filter" role="group" aria-label="Edge types">
          {EDGE_TYPES.map(({ type, label }) => (
            <button key={type} className={`edge-toggle edge-${type}`} aria-pressed={!hidden.has(type)} disabled={count(type) === 0} onClick={() => toggle(type)}>
              <i aria-hidden="true" />
              {label} <small>{count(type)}</small>
            </button>
          ))}
          {weakCount > 0 && (
            <button className="edge-toggle edge-weak" aria-pressed={weak} onClick={() => setWeak(value => !value)} title="Equal small or uniform values, which two calls can produce by chance">
              Weak matches <small>{weakCount}</small>
            </button>
          )}
        </div>
        {routines.length ? (
          <GraphView
            model={model}
            selected={selected}
            onSelect={entity => navigate(entity, 'stay')}
            ariaLabel="Interactive call relationship graph"
            className="dependency-graph"
            legend={[
              { label: 'Routine (size: calls)', swatch: colors.accent },
              { label: 'Selected', swatch: colors.highlight },
              { label: 'Call (width: calls)', swatch: colors.muted, shape: 'line' },
              ...(flow.edges.length
                ? [
                    { label: 'Read after write (true dependency)', swatch: colors.info, shape: 'line' as const },
                    { label: 'Write after read (a copy removes it)', swatch: colors.warning, shape: 'dash' as const },
                    { label: 'Write after write (a copy removes it)', swatch: colors.danger, shape: 'dash' as const },
                  ]
                : []),
            ]}
            toolbar={
              spanId !== null && (
                <button className="graph-button" onClick={() => navigate({ kind: 'span', id: spanId }, 'routines')}>
                  Open {shortName(spanName(index, spanId))} →
                </button>
              )
            }
          />
        ) : (
          <Empty>No call relationships in this scope.</Empty>
        )}
        <Note>
          Layers run from callers (top) to callees, and from the calls that wrote data to those that used it. Node size is the observed call count; edge width the calls along that edge. Every routine in scope is
          drawn; select one to highlight its direct neighborhood and use Focus to hide the rest. Data edges run from the earlier call to the later one that used
          the same data; they are sums over calls, not a causal execution DAG.
        </Note>
      </Panel>
      <Panel eyebrow="DIRECT CALL EDGES" title="Relationship counts and cost" aside={`${edges.length} edges`}>
        <div className="edge-list">
          {edges.slice(0, LIST_LIMIT).map(edge => (
            <button key={`${edge.from}:${edge.to}`} onClick={() => navigate({ kind: 'span', id: edge.to }, 'stay')}>
              <span>
                {spanName(index, edge.from)} <b>→</b> {spanName(index, edge.to)}
              </span>
              <strong>{formatInteger(edge.calls)} calls</strong>
              <span>{formatNs(edge.inclusiveWallNs)} child wall sum</span>
            </button>
          ))}
        </div>
        {edges.length > LIST_LIMIT && <Note>{edges.length - LIST_LIMIT} more edges with fewer calls are not listed.</Note>}
        {edges.length === 0 && <Empty>No direct caller/callee edges were recorded.</Empty>}
      </Panel>
      <Panel
        eyebrow="DATA DEPENDENCIES"
        title="Which calls used data of other calls"
        aside={flow.recorded ? `${dataEdges.length} shown · evidence complete in ${flow.complete} of ${flow.runs} runs` : undefined}
      >
        {flow.recorded === 0 ? (
          <Empty>
            No data flow was recorded in this scope. Enable the <code>dataflow</code> feature and declare the data of each function with{' '}
            <code>#[trace(flow)]</code>.
          </Empty>
        ) : (
          <>
            {dataEdges.length > 0 && (
              <div className="edge-list data-edge-list">
                {dataEdges.slice(0, LIST_LIMIT).map(edge => (
                  <button key={`${edge.from}:${edge.to}:${edge.kind}`} onClick={() => navigate({ kind: 'span', id: edge.to }, 'stay')}>
                    <span>
                      {spanName(index, edge.from)} <b>→</b> {spanName(index, edge.to)}
                      <small>{edge.values.join(', ')}</small>
                    </span>
                    <strong className={`edge-kind edge-${edge.kind}`}>{DATA_EDGE_LABEL[edge.kind]}</strong>
                    <span>
                      {formatInteger(edge.count)}× in {edge.runs} {edge.runs === 1 ? 'run' : 'runs'}
                      <small>{edgeEvidence(edge)}</small>
                    </span>
                  </button>
                ))}
              </div>
            )}
            {dataEdges.length === 0 && <Empty>No data dependency matches the edge types chosen above.</Empty>}
            {dataEdges.length > LIST_LIMIT && <Note>{dataEdges.length - LIST_LIMIT} more data edges are not listed.</Note>}
            {flow.truncated > 0 && <Note>The recording limit cut the data flow of {flow.truncated} runs, so edges are missing there.</Note>}
            <Note>
              Only data declared with <code>#[trace(flow)]</code> is visible. A missing edge does not show that two calls are independent: globals,
              thread_local! state, interior mutability, I/O and functions without a declaration are not recorded.
            </Note>
          </>
        )}
      </Panel>
      <Panel
        eyebrow="CAUSAL EVIDENCE"
        title="Segment dependencies"
        aside={selectedRoot ? `${selectedRoot.execution.status} · ${selectedRoot.execution.dependencies.length} edges` : 'Select a run above'}
      >
        {!selectedRoot ? (
          <div className="causal-run-list">
            {index.profile.roots.slice(0, 12).map(root => (
              <button key={root.uid} onClick={() => navigate({ kind: 'root', uid: root.uid }, 'stay')}>
                {shortName(rootName(index, root))} · {root.uid.slice(0, 12)} <strong>{root.execution.dependencies.length} causal edges</strong>
              </button>
            ))}
          </div>
        ) : selectedRoot.execution.dependencies.length ? (
          <div className="causal-edge-list">
            {selectedRoot.execution.dependencies.slice(0, LIST_LIMIT).map((edge, position) => (
              <button key={position} onClick={() => navigate({ kind: 'root', uid: selectedRoot.uid }, 'timeline')}>
                <strong>{edge.kind}</strong>
                <span>
                  {describeSegment(edge.from)} → {describeSegment(edge.to)}
                </span>
              </button>
            ))}
            {selectedRoot.execution.dependencies.length > LIST_LIMIT && (
              <Note>{selectedRoot.execution.dependencies.length - LIST_LIMIT} more segment dependencies are not listed.</Note>
            )}
          </div>
        ) : (
          <Empty>
            This run has no explicit segment dependencies. Its evidence is <strong>{selectedRoot.execution.status}</strong>, so an exact critical path
            cannot be inferred. The caller graph above remains useful for call frequency and aggregate cost.
          </Empty>
        )}
      </Panel>
    </div>
  );
}
