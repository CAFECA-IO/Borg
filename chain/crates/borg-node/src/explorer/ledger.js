// Info: (20261220 - Luphia) Recompute each seat's integer share from its recorded work independently of the node.
window.BorgLedger = (m, seats, history) => {
  try {
    const uint = (x) => {
      if (typeof x !== "string" && !Number.isSafeInteger(x))
        throw Error("unsafe number");
      if (!/^(0|[1-9][0-9]*)$/.test(String(x))) throw Error("invalid integer");
      return BigInt(x);
    };
    const sum = (list) => list.reduce((s, n) => s + n, 0n);
    const limit = uint(m.cap);
    const budget = uint(m.regen) / 20n;
    const pool = budget < limit ? budget : limit;
    const proposals = (pool * uint(m.proposalBps)) / 10000n;
    if (
      uint(m.proposalBps) > 10000n ||
      seats.length !== 4 ||
      seats.some(
        (x) =>
          uint(x.id ?? x.seat) === 0n ||
          typeof x.eligible !== "boolean" ||
          uint(x.weight) === 0n,
      ) ||
      new Set(seats.map((x) => String(x.id ?? x.seat))).size !== seats.length
    )
      return false;
    if (history !== undefined) {
      const passes = uint(m.passes);
      const available = uint(m.sponsored) + uint(m.carried);
      const paid = passes === 0n ? 0n : (available / passes) * passes;
      if (
        !Array.isArray(history) ||
        BigInt(history.length) !== passes ||
        history.some((id) => uint(id) === 0n) ||
        paid !== uint(m.historyPaid) ||
        available - paid !== uint(m.carryOut) ||
        uint(m.burned) !==
          sum(
            [m.feeBurn, m.penalties, m.protocolBurn, m.otherBurn].map(uint),
          ) ||
        uint(m.opening) + uint(m.minted) !== uint(m.closing) + uint(m.burned) ||
        uint(m.tips) !== sum(seats.map((x) => uint(x.tips))) ||
        new Set(seats.map((x) => x.recipient.toLowerCase())).size !==
          seats.length
      )
        return false;
    }
    const awards = seats.map(() => 0n);
    let unissued = 0n;
    for (const [value, score] of [
      [proposals, (x) => uint(x.proposals)],
      [pool - proposals, (x) => uint(x.votes) * uint(x.weight)],
    ]) {
      const scores = seats.map((x) => (x.eligible === true ? score(x) : 0n));
      const denominator = sum(scores);
      if (denominator === 0n) unissued += value;
      else
        scores.forEach((v, i) => {
          awards[i] += (value * v) / denominator;
        });
    }
    return (
      budget === uint(m.budget) &&
      budget - pool === uint(m.excess) &&
      sum(awards) === uint(m.paid) &&
      unissued === uint(m.unissued) &&
      pool - sum(awards) - unissued === uint(m.rounding) &&
      awards.every((x, i) => x === uint(seats[i].paid))
    );
  } catch {
    return false;
  }
};
