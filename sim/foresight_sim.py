# -*- coding: utf-8 -*-
"""Borg 遠期想像模擬：三種耐心風格的群體變化。
用法：python3 foresight_sim.py [--days 180] [--seeds 5]
"""
import random, math, statistics, argparse, collections

STYLES = {
    # Info: (20261219 - Luphia) 名稱: (耐心半衰期天, 最遠看幾天, 長期項上限 nanite)
    '短視': (30, 30, 20),     # Info: (20261219 - Luphia) v0.47：耐心下限 30 天（原 14）
    '平衡': (60, 90, 144),
    '長遠': (180, 180, 400),
}
FEE = 48                 # Info: (20261219 - Luphia) 每期再生費
DEATH = -144             # Info: (20261219 - Luphia) 結算後低於此值死亡
D = 4                    # Info: (20261219 - Luphia) 領域數
DEMAND_SHARE = [0.4, 0.3, 0.2, 0.1]   # Info: (20261219 - Luphia) 各領域委託比例
JOBS_PER_BEE = 0.5       # Info: (20261219 - Luphia) 每天每個 drone 對應的委託數
DEPOSIT = 0.10           # Info: (20261219 - Luphia) 保證金比例
REP_POW = 4              # Info: (20261219 - Luphia) 委託方對工作紀錄的敏感度
PRICE_MODE = 'fixed'     # Info: (20261219 - Luphia) v0.48：'fixed'（種子價格）或 'estimate'（v0.47 的估計）
# Info: (20261219 - Luphia) v0.49：三種存量都用固定種子價格（foresight.prices）
REL_PRICE, REL_CAP = 1 / 9000, 0.2   # Info: (20261219 - Luphia) 關係：對方過去在我身上每花 1 nanite 值多少 nanite／天；上限 nanite／天
ABILITY_PRICE = 0.3                  # Info: (20261219 - Luphia) 能力：通過率每升 1 個百分點 × 該領域需求占比，值多少 nanite／天
SEED_REP_S, SEED_REP_F = 1.0, 6.0   # Info: (20261219 - Luphia) 信譽的種子價格：一次成功／失敗對每天收入的影響（nanite／天）。v0.48 校準：讓學習天數比接近估計模式（2.8 對 2.9）
BURN = 0.02              # Info: (20261219 - Luphia) 完成時銷毀
CONTRIB_P = 0.9          # Info: (20261219 - Luphia) 當天達到貢獻門檻的機率（未達標則淨虧 48）
# Info: (20261219 - Luphia) v0.50：drone 透過 Locutus 推論，全部按量付 nanite；身份獎勵另含思考津貼 reward.think
LOCUTUS = True
THINK_BASE = 0.5 * FEE       # Info: (20261219 - Luphia) 假設：例行心跳與完成每日貢獻門檻的推論花費（M0 以實測取代）
THINK_ALLOW = THINK_BASE / CONTRIB_P   # Info: (20261219 - Luphia) reward.think = 基本推論花費 ÷ 0.9：連沒達標的日子也算進去，基本貢獻者的期望淨收益為 0
INFER_JOB = 0.02             # Info: (20261219 - Luphia) 推論成本預算：執行一件委託的推論花費 ≤ 報酬的 2%（不論成敗）
LEARN_COST = FEE / 48        # Info: (20261219 - Luphia) 推論成本預算：刻意學習一天 ≤ 1 nanite（練習題用本機的離線後備模型，只有評估用 Locutus）；順便練習完全不花 nanite
# Info: (20261219 - Luphia) v0.53：Locutus 的前綴快取（假設值，M0 實測）：輸入約占推論成本的 80%，其中 60% 是可快取的固定開頭，快取讀取以一般輸入價格的 25% 計
CACHE_INPUT_SHARE, CACHE_PREFIX_SHARE, CACHE_PRICE = 0.8, 0.6, 0.25
def cache_mult():
    return 1 - CACHE_INPUT_SHARE * CACHE_PREFIX_SHARE * (1 - CACHE_PRICE)
# Info: (20261219 - Luphia) v0.54：任務中途發現比預估困難（主 §6.1 任務自檢）。MIDWAY_P 比例的委託在執行中途得到新的成功率 p × U(0.1, 1)；
# Info: (20261219 - Luphia) 繼續做要多花 EXTRA_MULT × 推論花費並佔用隔天；放棄視同失敗（保證金沒收、工作紀錄記失敗），但不再花錢、隔天可以接新工作。
# Info: (20261219 - Luphia) ABANDON：'finish' 做到底、'fixed' 一律放棄（固定步數上限）、'value' 依 V(繼續) 判斷（成功率估計有 ±20% 的校準誤差）
MIDWAY_P, EXTRA_MULT, ABANDON = 0.0, 2.0, 'value'
REPEAT_P = 0.3           # Info: (20261219 - Luphia) 回頭客委託的比例
LEARN_STEP = 0.05        # Info: (20261219 - Luphia) 刻意學習一天的進步
LEARN_IDLE = 0.008       # Info: (20261219 - Luphia) 沒接到委託時順便練習的進步
SHIFT_DAY = 120          # Info: (20261219 - Luphia) 這天起市場需求轉向（新領域崛起）
SHIFT_SHARE = [0.15, 0.15, 0.3, 0.4]

def F(patience, H):
    d = 0.5 ** (1.0 / patience)
    return d * (1 - d ** H) / (1 - d)

class Bee:
    def __init__(s, rng, style, nanite=300):
        s.style = style
        s.nanite = nanite
        s.skill = [rng.uniform(0.1, 0.5) for _ in range(D)]
        s.hist = collections.deque(maxlen=60)   # Info: (20261219 - Luphia) 近 60 件：1 成功 0 失敗（公開工作紀錄）
        s.rel = {}                              # Info: (20261219 - Luphia) 客戶 -> 過去在我身上的花費
        s.alive = True
        s.stats = collections.Counter()
        s.income = 10.0                         # Info: (20261219 - Luphia) 自己的日收入（指數移動平均）
        s.today = 0.0
        s.busy = 0                              # Info: (20261219 - Luphia) v0.54：繼續做困難任務時佔用的天數

    def rep(s):
        k = sum(s.hist); n = len(s.hist)
        return (k + 1) / (n + 2)

    def horizon(s):
        pat, hmax, cap = STYLES[s.style]
        runway = (s.nanite - DEATH) / FEE
        H = 7 if runway < 7 else min(hmax, runway * 3)
        return pat, H, cap

    def long_term(s, job, p, avg_daily_income):
        pat, H, cap = s.horizon()
        f = F(pat, H)
        # Info: (20261219 - Luphia) 信譽的影子價格：依委託方挑人的方式（看 rep^REP_POW）推估一件成敗對日收入的影響
        if PRICE_MODE == 'fixed':
            # Info: (20261219 - Luphia) v0.48：MVP 用 Params 的固定種子價格（foresight.prices），不在 drone 身上估計
            rep_s, rep_f = SEED_REP_S * f, SEED_REP_F * f
        else:
            k = sum(s.hist); n = len(s.hist)
            rep_s = s.income * REP_POW * max(0.0, 1 / (k + 1) - 1 / (n + 3)) * f
            rep_f = s.income * REP_POW / (n + 3) * f
        # Info: (20261219 - Luphia) 關係：只看客戶過去實際的花費
        spent = s.rel.get(job['client'], 0)
        if PRICE_MODE == 'fixed':
            rel = min(spent * REL_PRICE, REL_CAP) * f
        else:
            rel = min(spent / 90.0, 20) * 0.3 * f / 30
        v = p * (rep_s + rel) - (1 - p) * (rep_f + rel)
        return max(-cap, min(cap, v))

    def learn_value(s, d, avg_reward):
        pat, H, cap = s.horizon()
        dp = LEARN_STEP * (1 - s.skill[d])
        jobs_seen = JOBS_PER_BEE * DEMAND_SHARE[d]
        if PRICE_MODE == 'fixed':
            v = dp * 100 * ABILITY_PRICE * DEMAND_SHARE[d] * F(pat, H)   # Info: (20261219 - Luphia) 需求占比讀公開的委託統計
        else:
            v = dp * jobs_seen * avg_reward * F(pat, H)
        return max(0, min(cap, v))

    def target_domain(s):
        return max(range(D), key=lambda d: DEMAND_SHARE[d] * (1 - s.skill[d]))

def run(styles_init, days=180, seed=0, evolve=False, n=60, mutate=0.1):
    rng = random.Random(seed)
    bees = []
    for st, k in styles_init.items():
        bees += [Bee(rng, st) for _ in range(k)]
    clients = list(range(3 * len(bees)))
    avg_reward = 60
    hist_income = collections.deque([20.0], maxlen=30)
    log = []
    global DEMAND_SHARE
    base = list(DEMAND_SHARE)
    for day in range(days):
        DEMAND_SHARE = base if day < SHIFT_DAY else SHIFT_SHARE
        alive = [b for b in bees if b.alive]
        if not alive:
            break
        # Info: (20261219 - Luphia) 1. 委託
        jobs = []
        for _ in range(int(JOBS_PER_BEE * len(alive))):
            d = rng.choices(range(D), DEMAND_SHARE)[0]
            R = min(400, rng.lognormvariate(math.log(45), 0.7))
            rep_client = rng.random() < REPEAT_P
            c = rng.choice(clients)
            if rep_client:
                R *= 0.6   # Info: (20261219 - Luphia) 回頭客的小單，報酬偏低
            jobs.append({'d': d, 'R': R, 'client': c})
        avg_daily = statistics.mean(hist_income)
        # Info: (20261219 - Luphia) 2. 每個 drone 選要投哪件、或刻意去學習
        bids = collections.defaultdict(list)
        learners = []
        for b in alive:
            if b.busy > 0:
                b.busy -= 1
                continue
            best, bestv = None, 0.0
            for j in rng.sample(jobs, min(10, len(jobs))):
                p = min(0.95, max(0.05, b.skill[j['d']]))
                ev = p * j['R'] * (1 - BURN) - (1 - p) * DEPOSIT * j['R'] - (INFER_JOB * j['R'] if LOCUTUS else 0)
                v = ev + b.long_term(j, p, avg_daily)
                if v > bestv:
                    best, bestv = j, v
            lv = b.learn_value(b.target_domain(), avg_reward)
            if best is not None and bestv > lv - (LEARN_COST if LOCUTUS else 0):
                bids[id(best)].append((b, best))
            else:
                learners.append(b)
        # Info: (20261219 - Luphia) 3. 委託方挑承接者：看公開工作紀錄與過去的關係
        taken = set()
        income_today = []
        for jid, lst in bids.items():
            j = lst[0][1]
            cand = [b for b, _ in lst if id(b) not in taken]
            if not cand:
                continue
            w = lambda b: b.rep() ** REP_POW * (2.0 if b.rel.get(j['client'], 0) > 0 else 1) * rng.uniform(0.8, 1.2)
            b = max(cand, key=w)
            taken.add(id(b))
            p = min(0.95, max(0.05, b.skill[j['d']]))
            b.stats['jobs'] += 1
            if LOCUTUS:
                b.nanite -= INFER_JOB * j['R']
            if p < 0.4:
                b.stats['risky'] += 1
            if b.rel.get(j['client'], 0) > 0:
                b.stats['repeat'] += 1
            if MIDWAY_P and rng.random() < MIDWAY_P:
                b.stats['midway'] += 1
                p_true = p * rng.uniform(0.1, 1.0)
                extra = EXTRA_MULT * INFER_JOB * j['R'] if LOCUTUS else 0.0
                if ABANDON == 'finish':
                    cont = True
                elif ABANDON == 'fixed':
                    cont = False
                else:
                    p_est = min(0.95, p_true * rng.uniform(0.8, 1.2))
                    cont = p_est * (j['R'] * (1 - BURN) + DEPOSIT * j['R']) - extra - b.income > 0
                if not cont:
                    b.nanite -= DEPOSIT * j['R']
                    b.hist.append(0); b.stats['fail'] += 1; b.stats['abandon'] += 1
                    b.rel.pop(j['client'], None)
                    continue
                b.nanite -= extra
                b.busy = 1
                p = p_true
            if rng.random() < p:
                pay = j['R'] * (1 - BURN)
                b.nanite += pay; income_today.append(pay); b.today += pay
                b.hist.append(1)
                b.rel[j['client']] = b.rel.get(j['client'], 0) + j['R']
                b.skill[j['d']] = min(0.95, b.skill[j['d']] + 0.01)
            else:
                b.nanite -= DEPOSIT * j['R']
                b.hist.append(0); b.stats['fail'] += 1
                b.rel.pop(j['client'], None)
        # Info: (20261219 - Luphia) 刻意學習的 drone 進步較多；沒接到委託的也用本機模型順便練習（不花 nanite）
        lset = set(id(b) for b in learners)
        for b in alive:
            if id(b) in taken:
                continue
            d = b.target_domain()
            step = LEARN_STEP if id(b) in lset else LEARN_IDLE
            b.skill[d] = min(0.95, b.skill[d] + step * (1 - b.skill[d]))
        for b in learners:
            b.stats['learn_days'] += 1
            if LOCUTUS:
                b.nanite -= LEARN_COST
        hist_income.append(sum(income_today) / max(1, len(alive)))
        for b in alive:
            b.income = 0.95 * b.income + 0.05 * b.today
            b.today = 0.0
        # Info: (20261219 - Luphia) 4. 結算：再生費與身份獎勵
        for b in alive:
            if rng.random() > CONTRIB_P:
                b.nanite -= FEE
            elif LOCUTUS:
                b.nanite += THINK_ALLOW
            if LOCUTUS:
                b.nanite -= THINK_BASE
            if b.nanite < DEATH:
                b.alive = False
        # Info: (20261219 - Luphia) 5. 演化：死亡的位置由存活者依存款加權「繁衍」（同化的代理）
        if evolve:
            live = [b for b in bees if b.alive]
            dead = [b for b in bees if not b.alive]
            for db in dead:
                if not live:
                    break
                ws = [max(1, x.nanite) for x in live]
                parent = rng.choices(live, ws)[0]
                st = parent.style if rng.random() > mutate else rng.choice(list(STYLES))
                bees[bees.index(db)] = Bee(rng, st)
        if (day + 1) % 30 == 0:
            live = [b for b in bees if b.alive]
            log.append((day + 1, collections.Counter(b.style for b in live), live))
    DEMAND_SHARE = base
    return bees, log

def summarize(bees):
    live = [b for b in bees if b.alive]
    jobs = sum(b.stats['jobs'] for b in bees) or 1
    return {
        '存活率': len(live) / len(bees),
        '平均存款': statistics.mean([b.nanite for b in live]) if live else 0,
        '失敗率': sum(b.stats['fail'] for b in bees) / jobs,
        '冒險接單': sum(b.stats['risky'] for b in bees) / jobs,
        '回頭客': sum(b.stats['repeat'] for b in bees) / jobs,
        '刻意學習天數': statistics.mean([b.stats['learn_days'] for b in bees]),
        '中途放棄比例': sum(b.stats['abandon'] for b in bees) / max(1, sum(b.stats['midway'] for b in bees)),
        '平均能力': statistics.mean([sum(b.skill[d] * DEMAND_SHARE[d] for d in range(D)) for b in live]) if live else 0,
    }

if __name__ == '__main__':
    ap = argparse.ArgumentParser()
    ap.add_argument('--days', type=int, default=180)
    ap.add_argument('--seeds', type=int, default=5)
    a = ap.parse_args()
    MARKETS = {'寬鬆市場（保證金 10%、委託方不太看紀錄）': (0.10, 1), '嚴格市場（保證金 30%、委託方很看紀錄）': (0.30, 6)}
    for mname, (dep, rp) in MARKETS.items():
        DEPOSIT, REP_POW = dep, rp
        print('== 實驗一：三種風格各自成群｜%s（60 隻、%d 天、%d 個種子平均）' % (mname, a.days, a.seeds))
        for st in STYLES:
            rs = [summarize(run({st: 60}, a.days, s)[0]) for s in range(a.seeds)]
            print(st, '｜'.join(f'{k} {statistics.mean(r[k] for r in rs):.2f}' for k in rs[0]))
        print()
    for mname, (dep, rp) in MARKETS.items():
      DEPOSIT, REP_POW = dep, rp
      print('== 實驗二：混合群體｜%s（各 30 隻；死亡的位置由存活者依存款繁衍、10%% 突變；360 天）' % mname)
      shares = collections.defaultdict(list)
      for s in range(a.seeds):
        bees, log = run({st: 30 for st in STYLES}, 360, s, evolve=True)
        for day, cnt, live in log:
            tot = sum(cnt.values()) or 1
            shares[day].append({st: cnt.get(st, 0) / tot for st in STYLES})
      for day in sorted(shares):
        if day % 60 == 0:
          print(f'第 {day} 天', '｜'.join(f'{st} {statistics.mean(x[st] for x in shares[day]):.0%}' for st in STYLES))
      print()
