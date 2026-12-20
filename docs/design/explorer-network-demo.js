// Info: (20261220 - Luphia) Offline examples. No live node loads this adapter or the sample data.
window.networkPreview = (el, q, L, nav, refresh) => {
  const opts = { q, L, nav, refresh, sample: true };
  const end = 1797724800;
  if (q.get("tab") !== "compute") {
    const groups = [
      ["TW", 35],
      ["US", 28],
      ["JP", 22],
      ["DE", 16],
      ["SG", 14],
      ["NL", 13],
      ["CA", 10],
      ["FR", 10],
      ["AU", 7],
      ["IN", 6],
      ["GB", 5],
      ["BR", 4],
      ["ZA", 3],
      ["KR", 2],
      [null, 6],
    ];
    const versions = ["v0.48.2", "v0.48.1", "v0.48.0"];
    const nodes = [],
      stats = new Map();
    for (const [country, count] of groups) {
      for (let i = 0; i < count; i++) {
        const n = nodes.length;
        const version = versions[n % 9 === 1 ? 2 : n % 5 === 2 ? 1 : 0];
        stats.set(version, (stats.get(version) || 0) + 1);
        nodes.push({
          peer:
            "DEMO-" +
            (country || "XX") +
            "-PEER-" +
            String(n + 1).padStart(5, "0"),
          country,
          version,
          local: n === 0,
          direct: n > 0 && n % 5 === 2,
          seen: end - ((n * 197) % 2100),
        });
      }
    }
    return BorgNetwork.map(
      el,
      {
        enabled: true,
        total: nodes.length,
        countries: groups.map(([country, count]) => ({ country, count })),
        nodes,
        versions: Array.from(stats, ([version, count]) => ({ version, count })),
        geoip: true,
      },
      opts,
    );
  }
  const input = Number(q.get("input") || 1000),
    cached = Number(q.get("cached") || 0),
    output = Number(q.get("output") || 250);
  const seconds = Number(q.get("seconds") || 86400);
  if (
    [input, cached, output].some(
      (n) => !Number.isInteger(n) || n < 0 || n > 10000000,
    ) ||
    (!input && !output) ||
    cached > input ||
    ![3600, 86400, 604800].includes(seconds)
  )
    return BorgNetwork.compute(el, null, opts);
  const models = ["Orbit 8B", "Orbit 32B", "Nebula 70B"];
  const quotes = [
    [0, 1000000, 100000, 2000000],
    [0, 800000, 200000, 4000000],
    [0, 1200000, 250000, 2200000],
    [1, 1900000, 370000, 4200000],
    [1, 2000000, 260000, 5700000],
    [2, 3200000, 700000, 8200000],
  ].map(([m, a, b, c], i) => {
    const cost = Math.ceil(
      ((input - cached) * a + cached * b + output * c) / 1e6,
    );
    const requests = Math.floor(1e6 / cost);
    return {
      model: models[m],
      operator: "0xDEMO00" + String(i + 1) + "00FA" + String(100000 + i),
      input: a,
      cached: b,
      output: c,
      costMicro: cost,
      requests,
      tokens: requests * (input + output),
    };
  });
  const jobs = [42, 32, 0, 26, 23, 21];
  const workload = (id) => {
    let completed = 0,
      cost = 0;
    quotes.forEach((x, i) => {
      if (id !== undefined && id !== x.model) return;
      completed += jobs[i];
      cost += jobs[i] * Math.ceil((1024 * x.input + 128 * x.output) / 1e6);
    });
    return {
      windowCostMicro: String(cost),
      completed,
      outputPerSecond: (completed * 128) / 60,
      secondsPerBolt: 60000000 / cost,
      outputPerBolt: (completed * 128000000) / cost,
    };
  };
  const measurements = [
    { operators: 2, completed: 74 },
    { operators: 2, completed: 49 },
    { operators: 1, completed: 21 },
  ].map((v, i) => ({
    ...v,
    model: models[i],
    revision: "0x" + (i + 1).toString().repeat(64),
    tokenizer: "0x" + (i + 4).toString().repeat(64),
    ...workload(models[i]),
  }));
  const count = seconds === 3600 ? 110 : seconds === 86400 ? 2064 : 14312;
  const delivered = (n) => ({
    jobs: n,
    providers: 2,
    input: n * 740,
    output: n * 320,
    outputPerSecond: (n * 320) / seconds,
  });
  BorgNetwork.compute(
    el,
    {
      input,
      cached,
      output,
      operators: 6,
      quotes,
      height: 18248316,
      benchmark: {
        state: "partial",
        start: end - 60,
        end,
        expiresAt: end + 300,
        height: 18248314,
        operators: 5,
        eligible: 6,
        outputPerSecond: (144 * 128) / 60,
        workload: workload(),
        models: measurements,
        observer: "DEMO · Explorer observer",
      },
      usage: {
        start: end - seconds,
        end,
        state: "ok",
        coverage: { indexed: 18248316, head: 18248316, finalized: 18248314 },
        total: {
          ...delivered(count),
          peakMinutePerSecond: 42.667,
          providers: 4,
        },
        models: [
          { id: "21", usage: delivered(count / 2) },
          { id: "25", usage: delivered(count / 2) },
        ],
      },
    },
    opts,
  );
};
