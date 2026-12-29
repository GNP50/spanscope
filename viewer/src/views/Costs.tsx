import { useEffect, useMemo, useRef, useState } from 'react';
import { escapeHtml } from 'skeinmap';
import { asNumber, formatBytes, formatInteger, formatNs, formatPercent, spanName, type ProfileIndex } from '../model';
import { growthCurve, hasCosts, isThreadWait, parseCosts, type Cores, type Costs as CostData, type ExactProbe, type IoFunction, type Sampling, type SizeGrowth } from '../model/costs';
import { Empty, EntityLink, Note, Panel, SourceLocation, StatCard } from '../ui/components';
import { echarts, useThemeColors } from '../ui/theme';

const ORIGIN_LABEL: Record<string, string> = {
  program: 'program',
  dependency: 'dependency',
  standard_library: 'standard library',
  profiler: 'spanscope',
  unknown: 'unknown source',
};

const functions = (count: number) => `${count} ${count === 1 ? 'function' : 'functions'}`;

function Share({ value }: { value: number }) {
  return (
    <div className="costs-share">
      <div className="weight-track" aria-hidden="true">
        <div style={{ width: `${Math.min(100, value * 100)}%` }} />
      </div>
      <strong>{formatPercent(value, 1)}</strong>
    </div>
  );
}

function SamplingPanel({ index, sampling }: { index: ProfileIndex; sampling: Sampling | null }) {
  const [all, setAll] = useState(false);
  if (!sampling) {
    return (
      <Panel eyebrow="SAMPLER" title="Functions worth tracing">
        <Empty>
          Build with the <code>sampler</code> feature on Linux to find functions that take processor time but have no span.
        </Empty>
      </Panel>
    );
  }
  const share = (samples: number) => (sampling.samples ? samples / sampling.samples : 0);
  return (
    <Panel eyebrow="SAMPLER" title="Functions worth tracing" aside={`${formatInteger(sampling.samples)} samples of working threads · ${sampling.rateHz} per second of processor time`}>
      {sampling.suggestions.length === 0 ? (
        <Empty>{sampling.status === 'complete' ? 'No untraced function of the program takes 5% of the processor time.' : 'There are too few samples for a suggestion.'}</Empty>
      ) : (
        <div className="memory-table-wrap">
          <table className="memory-table" aria-label="Untraced functions that take processor time">
            <thead>
              <tr>
                <th scope="col">Untraced function</th>
                <th scope="col" title="Samples in it or in its untraced callees">Processor time</th>
                <th scope="col">In its own code</th>
                <th scope="col">Hidden in the time of</th>
              </tr>
            </thead>
            <tbody>
              {sampling.suggestions.map(item => (
                <tr key={`${item.name}:${item.file}:${item.line}`}>
                  <td>
                    <div className="costs-function">
                      <code>{item.name}</code>
                      <SourceLocation file={item.file} line={item.line} />
                    </div>
                  </td>
                  <td>
                    <Share value={item.share} />
                  </td>
                  <td>{formatPercent(share(item.ownSamples), 1)}</td>
                  <td>
                    {item.under.slice(0, 3).map(at => (
                      <div key={at.span}>
                        <EntityLink entity={{ kind: 'span', id: at.span }}>{spanName(index, at.span)}</EntityLink>
                      </div>
                    ))}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {sampling.functions.length > 0 && (
        <button className="graph-button costs-more" aria-expanded={all} onClick={() => setAll(!all)}>
          {all ? 'Hide all sampled functions' : 'Show all sampled functions'}
        </button>
      )}
      {all && (
        <div className="memory-table-wrap">
          <table className="memory-table" aria-label="All sampled functions">
            <thead>
              <tr>
                <th scope="col">Function</th>
                <th scope="col">Code of</th>
                <th scope="col">In its own code</th>
                <th scope="col">With callees</th>
              </tr>
            </thead>
            <tbody>
              {sampling.functions.map(item => (
                <tr key={`${item.name}:${item.file}:${item.line}`}>
                  <td>
                    <div className="costs-function">
                      {item.span === null ? <code>{item.name}</code> : <EntityLink entity={{ kind: 'span', id: item.span }}>{spanName(index, item.span)}</EntityLink>}
                      <small>{item.file && `${item.file}:${item.line}`}</small>
                    </div>
                  </td>
                  <td className="costs-origin">{ORIGIN_LABEL[item.origin] ?? item.origin}</td>
                  <td>{formatPercent(share(item.ownSamples), 1)}</td>
                  <td>{formatPercent(share(item.inclusiveSamples), 1)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {sampling.functionsOmitted > 0 && all && <Note>{formatInteger(sampling.functionsOmitted)} more functions are not in the profile.</Note>}
      <Note>
        {sampling.explanation} {formatInteger(sampling.outsideSpans)} samples were outside any span, {formatInteger(sampling.incompleteStacks)} lacked their
        callers, {formatInteger(sampling.lostSamples)} were lost.
      </Note>
    </Panel>
  );
}

function IoRow({ index, item }: { index: ProfileIndex; item: IoFunction }) {
  return (
    <tr>
      <td>
        <EntityLink entity={{ kind: 'span', id: item.span }}>{spanName(index, item.span)}</EntityLink>
      </td>
      <td>
        {formatInteger(item.calls)}
        <div>
          <small>{formatInteger(item.inclusiveCalls)} with callees</small>
        </div>
      </td>
      <td>
        {formatBytes(item.bytes)}
        <div>
          <small>{formatBytes(item.inclusiveBytes)} with callees</small>
        </div>
      </td>
      <td>
        {formatNs(item.totalNs)}
        <div>
          <small>{formatNs(item.inclusiveNs)} with callees</small>
        </div>
      </td>
      <td>
        {item.operations.length === 0 && 'only in callees'}
        {item.operations.map(operation => (
          <div key={operation.name}>
            <code>{operation.name}</code> × {formatInteger(operation.calls)}
            <small>
              {' '}
              {operation.kind === 'read' || operation.kind === 'write' ? `· ${formatBytes(operation.bytes / Math.max(1, operation.calls))} each ` : ''}· {formatNs(operation.totalNs)}
              {operation.errors > 0 && ` · ${formatInteger(operation.errors)} failed`}
            </small>
          </div>
        ))}
      </td>
    </tr>
  );
}

function IoPanel({ index, io }: { index: ProfileIndex; io: CostData['io'] }) {
  return (
    <Panel eyebrow="INPUT AND OUTPUT" title="Files, sockets and waiting" aside={io ? 'Charged to the innermost open span' : undefined}>
      {!io ? (
        <Empty>
          Build with the <code>io-tracker</code> feature on Linux to count reads, writes, file lookups and waits of each function.
        </Empty>
      ) : (
        <>
          {io.functions.length === 0 ? (
            <Empty>No traced function made an I/O call that this profile can see.</Empty>
          ) : (
            <div className="memory-table-wrap">
              <table className="memory-table" aria-label="I/O calls by function">
                <thead>
                  <tr>
                    <th scope="col">Function</th>
                    <th scope="col">Calls</th>
                    <th scope="col">Data</th>
                    <th scope="col">Time</th>
                    <th scope="col">Operations</th>
                  </tr>
                </thead>
                <tbody>
                  {io.functions.map(item => (
                    <IoRow key={item.span} index={index} item={item} />
                  ))}
                </tbody>
              </table>
            </div>
          )}
          <Note>{io.explanation}</Note>
        </>
      )}
    </Panel>
  );
}

function ThreadsPanel({ index, cores, io }: { index: ProfileIndex; cores: Cores | null; io: CostData['io'] }) {
  const waits = (io?.functions ?? [])
    .map(item => ({ span: item.span, operations: item.operations.filter(isThreadWait) }))
    .filter(item => item.operations.length > 0)
    .map(item => ({ ...item, totalNs: item.operations.reduce((sum, operation) => sum + operation.totalNs, 0) }))
    .sort((left, right) => right.totalNs - left.totalNs);
  return (
    <Panel
      eyebrow="THREADS"
      title="Waiting for each other"
      aside={cores ? `${cores.average.toFixed(1)} of ${cores.available} cores busy · ${formatInteger(cores.threads)} ${cores.threads === 1 ? 'thread' : 'threads'} with spans` : undefined}
    >
      {!io ? (
        <Empty>
          Build with the <code>io-tracker</code> feature on Linux to see which functions wait for a lock or for another thread.
        </Empty>
      ) : waits.length === 0 ? (
        <Empty>No traced function went to sleep to wait for another thread.</Empty>
      ) : (
        <div className="memory-table-wrap">
          <table className="memory-table" aria-label="Waits for other threads by function">
            <thead>
              <tr>
                <th scope="col">Function</th>
                <th scope="col">Time waiting, threads summed</th>
                <th scope="col">Waits</th>
              </tr>
            </thead>
            <tbody>
              {waits.map(item => (
                <tr key={item.span}>
                  <td>
                    <EntityLink entity={{ kind: 'span', id: item.span }}>{spanName(index, item.span)}</EntityLink>
                  </td>
                  <td>{formatNs(item.totalNs)}</td>
                  <td>
                    {item.operations.map(operation => (
                      <div key={operation.name}>
                        <code>{operation.name}</code> × {formatInteger(operation.calls)}
                        <small> · {formatNs(operation.totalNs)}</small>
                      </div>
                    ))}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {cores && <Note>{cores.explanation}</Note>}
    </Panel>
  );
}

function SizeChart({ growth, name }: { growth: SizeGrowth; name: string }) {
  const element = useRef<HTMLDivElement>(null);
  const colors = useThemeColors();
  useEffect(() => {
    if (!element.current) return;
    const chart = echarts.init(element.current);
    const curve = growthCurve(growth);
    chart.setOption({
      animation: false,
      grid: { left: 64, right: 20, top: 20, bottom: 40 },
      tooltip: { trigger: 'item' },
      xAxis: { type: 'value', name: 'size of the input', nameLocation: 'middle', nameGap: 26, nameTextStyle: { color: colors.muted }, axisLabel: { color: colors.muted }, splitLine: { show: false } },
      yAxis: { type: 'value', axisLabel: { color: colors.muted, formatter: (value: number) => formatNs(value) }, splitLine: { lineStyle: { color: colors.line } } },
      series: [
        {
          type: 'scatter',
          symbolSize: 8,
          itemStyle: { color: colors.accent },
          data: growth.points.map(point => ({ value: [point.size, point.meanNs], calls: point.calls })),
          tooltip: {
            formatter: (params: { data: { value: [number, number]; calls: number } }) =>
              escapeHtml(`Size ${params.data.value[0].toFixed(0)}: ${formatNs(params.data.value[1])} on average over ${params.data.calls} calls`),
          },
        },
        ...(curve.length ? [{ type: 'line', showSymbol: false, data: curve, lineStyle: { color: colors.highlight, width: 2 }, tooltip: { show: false } }] : []),
      ],
    });
    const observer = new ResizeObserver(() => chart.resize());
    observer.observe(element.current);
    return () => {
      observer.disconnect();
      chart.dispose();
    };
  }, [growth, colors]);
  return <div className="growth-chart" ref={element} role="img" aria-label={`Duration of ${name} by input size`} />;
}

function GrowthPanel({ index, growth }: { index: ProfileIndex; growth: CostData['growth'] }) {
  const [selected, setSelected] = useState(0);
  const item = growth?.functions[Math.min(selected, growth.functions.length - 1)];
  return (
    <Panel eyebrow="GROWTH PER CALL" title="How a call grows with its input" aside={growth ? functions(growth.functions.length) : undefined}>
      {!growth || !item ? (
        <Empty>
          Declare the size of an input with <code>#[trace(size = items.len())]</code> to see how the duration of a call grows with it.
        </Empty>
      ) : (
        <>
          <div className="growth-layout">
            <div className="growth-list">
              {growth.functions.map((entry, position) => (
                <button key={entry.span} className={`growth-row ${entry === item ? 'selected' : ''}`} aria-pressed={entry === item} onClick={() => setSelected(position)}>
                  <span>
                    <strong>{spanName(index, entry.span)}</strong>
                    <small>{formatInteger(entry.calls)} calls</small>
                  </span>
                  <span className={`growth-model ${entry.model === 'O(n²)' || entry.model === 'O(n³)' ? 'warn' : ''}`}>{entry.model ?? (entry.enoughData ? 'no fit' : 'few data')}</span>
                  <span>{entry.model && `± ${formatPercent(entry.error, 1)}`}</span>
                </button>
              ))}
            </div>
            <div className="growth-detail">
              <SizeChart growth={item} name={spanName(index, item.span)} />
              <EntityLink entity={{ kind: 'span', id: item.span }}>Open routine →</EntityLink>
            </div>
          </div>
          <Note>{growth.explanation}</Note>
        </>
      )}
    </Panel>
  );
}

function ProbeRow({ index, probe }: { index: ProfileIndex; probe: ExactProbe }) {
  const calls = asNumber(probe.calls);
  const share = (count: number | bigint) => formatPercent(calls ? asNumber(count) / calls : 0, 1);
  return (
    <tr>
      <td>
        <EntityLink entity={{ kind: 'span', id: asNumber(probe.span) }}>{spanName(index, asNumber(probe.span))}</EntityLink>
        <div>
          <small>
            {formatInteger(calls)} calls, {formatInteger(probe.distinct_args)} different arguments
          </small>
        </div>
      </td>
      <td>
        {formatNs(probe.repeated_ns)}
        <div>
          <small>of {formatNs(probe.total_ns)}</small>
        </div>
      </td>
      <td>
        {(probe.small_caches ?? []).map(cache => (
          <div key={asNumber(cache.entries)}>
            {asNumber(cache.entries) === 1 ? 'the last result' : `the last ${asNumber(cache.entries)} results`}: <strong>{share(cache.hits)}</strong>
          </div>
        ))}
      </td>
      <td>
        {(probe.top_args ?? []).slice(0, 5).map(argument => (
          <div key={argument.fingerprint}>
            <code>{argument.value ?? `#${argument.fingerprint}`}</code> × {formatInteger(argument.calls)}
          </div>
        ))}
      </td>
    </tr>
  );
}

function ProbePanel({ index, probes }: { index: ProfileIndex; probes: ExactProbe[] }) {
  return (
    <Panel eyebrow="REPEATED CALLS" title="Same arguments, computed again" aside={probes.length ? functions(probes.length) : undefined}>
      {probes.length === 0 ? (
        <Empty>
          Add <code>#[trace(memo_probe)]</code> to a function to count the calls that repeat earlier arguments.
        </Empty>
      ) : (
        <>
          <div className="memory-table-wrap">
            <table className="memory-table" aria-label="Repeated calls by function">
              <thead>
                <tr>
                  <th scope="col">Function</th>
                  <th scope="col">Time in repeated calls</th>
                  <th scope="col">Calls answered by keeping</th>
                  <th scope="col">Most repeated arguments</th>
                </tr>
              </thead>
              <tbody>
                {probes.map(probe => (
                  <ProbeRow key={asNumber(probe.span)} index={index} probe={probe} />
                ))}
              </tbody>
            </table>
          </div>
          <Note>
            Arguments are compared by a 64-bit fingerprint. <code>memo_probe(values)</code> also records their text, so use it only where they hold no secrets.
          </Note>
        </>
      )}
    </Panel>
  );
}

export function Costs({ index }: { index: ProfileIndex }) {
  const costs = useMemo(() => parseCosts(index), [index]);
  if (!hasCosts(index)) {
    return (
      <section className="panel compare-empty">
        <div className="eyebrow">HIDDEN COSTS</div>
        <h2>Nothing recorded yet</h2>
        <p>
          Build with <code>sampler</code> to find untraced functions that take time and with <code>io-tracker</code> to count I/O calls. Add{' '}
          <code>size = …</code> or <code>memo_probe</code> to a <code>#[trace]</code> attribute to see growth and repeated calls.
        </p>
      </section>
    );
  }
  const { cores, sampling, io, growth, probes } = costs;
  const steep = growth?.functions.filter(item => item.model === 'O(n²)' || item.model === 'O(n³)').length ?? 0;
  const operations = io?.functions.flatMap(item => item.operations) ?? [];
  const total = (waits: boolean, field: 'totalNs' | 'calls') =>
    operations.filter(operation => isThreadWait(operation) === waits).reduce((sum, operation) => sum + operation[field], 0);
  const repeatedNs = probes.reduce((sum, probe) => sum + asNumber(probe.repeated_ns), 0);
  return (
    <div className="panel-stack">
      <div className="stats-grid">
        <StatCard label="Functions to trace" value={sampling ? sampling.suggestions.length : '—'} detail="Untraced, with 5% of the time" accent />
        <StatCard label="Time in I/O calls" value={io ? formatNs(total(false, 'totalNs')) : '—'} detail={io ? `${formatInteger(total(false, 'calls'))} calls · threads summed` : 'Needs io-tracker'} />
        <StatCard
          label="Waiting for other threads"
          value={io ? formatNs(total(true, 'totalNs')) : '—'}
          detail={cores ? `${cores.average.toFixed(1)} of ${cores.available} cores busy` : 'Threads summed'}
        />
        <StatCard label="Steep growth" value={growth ? steep : '—'} detail="Functions that grow like n² or n³" tone={steep ? 'warn' : ''} />
        <StatCard label="Repeated work" value={probes.length ? formatNs(repeatedNs) : '—'} detail="Calls with arguments seen before" />
      </div>
      <SamplingPanel index={index} sampling={sampling} />
      <IoPanel index={index} io={io} />
      <ThreadsPanel index={index} cores={cores} io={io} />
      <GrowthPanel index={index} growth={growth} />
      <ProbePanel index={index} probes={probes} />
    </div>
  );
}
