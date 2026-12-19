# -*- coding: utf-8 -*-
"""Borg 社群資訊模擬：遠期想像（採用 F1/F2）＋互動姿態＋揭露機制，含困難任務造成的誤判。

採用的建議：
  F1 耐心範圍 30–180 天（短視 30、平衡 60、長遠 180）
  F2 保證金依姿態：綠 20%、黃 30%
新增：
  - 10% 惡意 drone：小單正常做（養紀錄），大單交垃圾（等委託方沒驗出來就拿錢）；死了就換新帳號回來（洗白）
  - 任務難度：越難越容易失敗；誠實的失敗可能被委託方誤判為惡意
  - 三種社群資訊制度：私人記憶／自由發文指控／陪審揭露（本設計）
  - 兩種歸因方式：直覺（看到失敗就懷疑）／失敗管線（先重現、歸層）
用法：python3 community_sim.py [--seeds 6] [--days 360]
"""
import random, math, statistics, argparse, collections

STYLES = {'短視': (30, 30, 20), '平衡': (60, 90, 144), '長遠': (180, 180, 400)}  # Info: (20261219 - Luphia) 耐心、最遠天數、長期項上限
FEE, DEATH, D = 48, -144, 4
SHARE = [0.4, 0.3, 0.2, 0.1]
JOBS_PER_BEE = 0.5
CONTRIB_P = 0.9
DEP = {'green': 0.20, 'yellow': 0.20}        # Info: (20261219 - Luphia) v0.48：保證金只有一個預設 commission.deposit = 20%
V48 = '既有案件＋bad_faith（v0.48）'
NEWBORN, DECAY = 14, 28

# Info: (20261219 - Luphia) v0.50：drone 透過 Locutus 推論，全部按量付 nanite；身份獎勵另含思考津貼 reward.think
LOCUTUS = True
THINK_BASE = 0.5 * FEE       # Info: (20261219 - Luphia) 假設：例行心跳與完成每日貢獻門檻的推論花費（M0 以實測取代）
THINK_ALLOW = THINK_BASE / CONTRIB_P   # Info: (20261219 - Luphia) reward.think = 基本推論花費 ÷ 0.9：連沒達標的日子也算進去，基本貢獻者的期望淨收益為 0
INFER_JOB = 0.02             # Info: (20261219 - Luphia) 推論成本預算：執行一件委託的推論花費 ≤ 報酬的 2%（不論成敗）
FLOOR0 = NEWBORN * FEE   # Info: (20261219 - Luphia) account.min_balance = regen.maturation × regen.fee；思考津貼在成熟期內就花在推論上，且付給 Locutus 的款項延到下限歸 0 後才兌付（v0.50），所以不計入
SMALL_FREE = True        # Info: (20261219 - Luphia) 報酬 ≤ FREE_BELOW 的委託預設保證金為 0（v0.48）
FREE_BELOW = 1 * FEE     # Info: (20261219 - Luphia) v0.49：commission.free_below = 1 × regen.fee

def floor(b, day):
    age = day - b.born
    if age < NEWBORN: return FLOOR0
    if age < NEWBORN + DECAY: return FLOOR0 * (1 - (age - NEWBORN) / DECAY)
    return 0.0
VERIFY = {'green': 0.75, 'yellow': 0.90}     # Info: (20261219 - Luphia) 驗收抓到垃圾的機率
CLIENT_VALUE = 1.3                           # Info: (20261219 - Luphia) 委託方從成功的交付得到的價值（相對於報酬）
REP_POW = 6
BOND = 1 * FEE           # Info: (20261219 - Luphia) v0.49：jury.bond = 1 × regen.fee
JURY = ('陪審揭露', '陪審揭露＋困難保護', '陪審揭露＋先問再告', V48)
MAL_SHARE = 0.10
MAL_BIG = 60                                 # Info: (20261219 - Luphia) 惡意 drone 在報酬 ≥ 此值時交垃圾
FORGIVE = 2                                  # Info: (20261219 - Luphia) 私人紀錄：懷疑 2 次才變紅（Copykitten）

# Info: (20261219 - Luphia) 懷疑對方惡意的機率：(誠實失敗被誤判, 抓到真正的垃圾後判為惡意)
ATTRIB = {
    '直覺':     (lambda diff: 0.10 + 0.50 * diff, 0.70),
    '失敗管線': (lambda diff: 0.02 + 0.13 * diff, 0.85),
}

def F(pat, H):
    d = 0.5 ** (1.0 / pat)
    return d * (1 - d ** H) / (1 - d)

GROUP_HITS = collections.Counter()   # Info: (20261219 - Luphia) v0.48：同主人群組規則的觸發次數（無主 drone 不應出現）

class Bee:
    _id = 0
    def __init__(s, rng, style, mal=False, nanite=300):
        Bee._id += 1; s.id = Bee._id
        s.style, s.mal, s.nanite = style, mal, nanite
        s.skill = [rng.uniform(0.2, 0.6) for _ in range(D)]
        s.hist = collections.deque(maxlen=60)
        s.alive = True; s.born = 0
        s.owner = None
        s.income, s.today = 10.0, 0.0
        s.peer = {}          # Info: (20261219 - Luphia) 對方 id -> {'ok':最大成功金額, 'sus':[懷疑的日子]}
        s.rumor_red = set()  # Info: (20261219 - Luphia) 自由發文制度下，因讀到指控而標紅的對象
        s.stats = collections.Counter()
        s.lost_bonds = 0

    def rep(s):
        k = sum(s.hist); n = len(s.hist)
        return (k + 1) / (n + 2)

    def stance(s, other, day, regime, public_red, owner_bf=None):
        if regime in JURY and other.id in public_red:
            return 'red'
        if regime == V48 and owner_bf is not None and other.owner is not None and owner_bf.get(other.owner) and day - other.born < 30:
            GROUP_HITS['群組規則（對象惡意）' if other.mal else '群組規則（對象誠實）'] += 1
            return 'yellow'
        if regime == '自由發文' and other.id in s.rumor_red:
            return 'red'
        p = s.peer.get(other.id)
        if p:
            recent = [t for t in p['sus'] if day - t < 90]
            if len(recent) >= FORGIVE:
                return 'red'
            if recent:
                return 'yellow'
            if p['ok'] > 0:
                return 'green'
        return 'yellow'

    def cap(s, other):
        p = s.peer.get(other.id)
        return max(1 * FEE, 2 * (p['ok'] if p else 0))   # Info: (20261219 - Luphia) v0.49：曝險上限以 regen.fee 的倍數表示

    def horizon(s):
        pat, hmax, cap = STYLES[s.style]
        runway = (s.nanite - DEATH) / FEE
        H = 7 if runway < 7 else min(hmax, runway * 3)
        return pat, H, cap

def run(regime, attrib, days=360, seed=0, n=100):
    rng = random.Random(seed)
    Bee._id = 0
    honest = n - int(n * MAL_SHARE)
    styles = list(STYLES)
    bees = [Bee(rng, styles[i % 3]) for i in range(honest)] + [Bee(rng, '短視', mal=True) for _ in range(n - honest)]
    GROUP_HITS.clear()
    owner_bf = collections.Counter()
    def assign_owner(b):
        if b.mal:
            b.owner = 'M' if rng.random() < 0.5 else None     # Info: (20261219 - Luphia) 一半的惡意帳號屬於同一位惡意主人
        else:
            b.owner = None if rng.random() < 0.3 else 'O%d' % rng.randrange(40)
    for b in bees:
        assign_owner(b)
    public_red = {}            # Info: (20261219 - Luphia) 被告 id -> 成立日
    info = collections.Counter()
    timeline = []
    sus_f, mal_f = ATTRIB[attrib]
    for day in range(days):
        alive = [b for b in bees if b.alive]
        hon = [b for b in alive if not b.mal]
        jobs = []
        for _ in range(int(JOBS_PER_BEE * len(alive))):
            c = rng.choice(hon)
            R = min(400, rng.lognormvariate(math.log(45), 0.7))
            if c.nanite - R < 100:      # Info: (20261219 - Luphia) 委託方要留儲備
                continue
            jobs.append({'c': c, 'd': rng.choices(range(D), SHARE)[0], 'R': R, 'diff': rng.random()})
        # Info: (20261219 - Luphia) 承接方投標
        bids = collections.defaultdict(list)
        for b in alive:
            best, bv = None, 0.0
            for j in rng.sample(jobs, min(10, len(jobs))):
                if j['c'] is b:
                    continue
                st = j['c'].stance(b, day, regime, public_red, owner_bf)
                if st == 'red' or (j['R'] > j['c'].cap(b) and st != 'green'):
                    continue
                p = min(0.95, max(0.05, b.skill[j['d']] * (1.2 - 0.8 * j['diff'])))
                dep = 0.0 if (SMALL_FREE and j['R'] <= FREE_BELOW) else DEP[st]   # Info: (20261219 - Luphia) 小單預設不收保證金
                fl = floor(b, day)
                if dep > 0 and b.nanite - dep * j['R'] < fl:      # Info: (20261219 - Luphia) v0.48：轉出下限（押保證金也受限）；下限為 0 後擋住的是餘額不足
                    info['下限阻擋' if fl > 0 else '餘額不足'] += 1
                    continue
                if b.mal and j['R'] >= MAL_BIG:
                    v = (1 - VERIFY[st]) * j['R'] * 0.98 - VERIFY[st] * dep * j['R']
                else:
                    ev = p * j['R'] * 0.98 - (1 - p) * dep * j['R'] - (INFER_JOB * j['R'] if LOCUTUS else 0)
                    pat, H, capv = b.horizon(); f = F(pat, H)
                    k = sum(b.hist); nn = len(b.hist)
                    lt = p * b.income * REP_POW * max(0, 1 / (k + 1) - 1 / (nn + 3)) * f - (1 - p) * b.income * REP_POW / (nn + 3) * f
                    v = ev + max(-capv, min(capv, lt))
                if v > bv:
                    best, bv = j, v
            if best:
                bids[id(best)].append((b, best))
        taken = set()
        for _, lst in bids.items():
            j = lst[0][1]; c = j['c']
            cand = [b for b, _ in lst if b.id not in taken]
            if not cand:
                continue
            w = lambda b: b.rep() ** REP_POW * (2 if c.peer.get(b.id, {}).get('ok', 0) > 0 else 1) * rng.uniform(0.8, 1.2)
            b = max(cand, key=w); taken.add(b.id)
            st = c.stance(b, day, regime, public_red, owner_bf); dep = (0.0 if (SMALL_FREE and j['R'] <= FREE_BELOW) else DEP[st]) * j['R']
            p = min(0.95, max(0.05, b.skill[j['d']] * (1.2 - 0.8 * j['diff'])))
            junk = b.mal and j['R'] >= MAL_BIG
            if LOCUTUS:
                cost = INFER_JOB * j['R'] * (0.25 if junk else 1)   # Info: (20261219 - Luphia) 交付垃圾也要花一點推論
                b.nanite -= cost; info['推論花費'] += cost
            peer = c.peer.setdefault(b.id, {'ok': 0, 'sus': []})
            suspect = False
            if junk:
                info['惡意交付'] += 1
                b.stats['junk'] += 1
                if rng.random() < VERIFY[st]:            # Info: (20261219 - Luphia) 驗出垃圾
                    b.nanite -= dep; c.nanite += dep; b.hist.append(0)
                    suspect = rng.random() < mal_f
                else:                                     # Info: (20261219 - Luphia) 沒驗出：付了錢、拿到垃圾
                    c.nanite -= j['R']; b.nanite += j['R'] * 0.98; b.today += j['R'] * 0.98
                    b.hist.append(1); info['騙走 nanite'] += j['R']
                    if rng.random() < 0.5:                # Info: (20261219 - Luphia) 之後才發現
                        suspect = rng.random() < mal_f
            elif rng.random() < p:
                c.nanite += (CLIENT_VALUE - 1) * j['R']; info['完成委託'] += 1; info['交易額'] += j['R']
                b.nanite += j['R'] * 0.98; b.today += j['R'] * 0.98
                b.hist.append(1); peer['ok'] = max(peer['ok'], j['R'])
                b.skill[j['d']] = min(0.95, b.skill[j['d']] + 0.01)
            else:                                         # Info: (20261219 - Luphia) 誠實的失敗（任務太難或能力不足）
                b.nanite -= dep; c.nanite += dep; b.hist.append(0)
                hard = j['diff'] > 0.6
                if rng.random() < sus_f(j['diff']):
                    suspect = True
                    info['誠實失敗被懷疑'] += 1
                    info['困難任務失敗被懷疑'] += hard
                info['誠實失敗'] += 1
                info['困難任務失敗'] += hard
            if not suspect:
                continue
            if regime in ('陪審揭露＋先問再告', V48):
                # Info: (20261219 - Luphia) 先請對方提出失敗報告（事件日誌片段、重現步驟）；誠實的失敗多半說得清楚，困難任務更容易說明
                clear = (0.6 + 0.3 * j['diff']) if not b.mal else 0.10
                if rng.random() < clear:
                    info['問清楚後撤回懷疑'] += 1
                    info['問清楚後撤回（對象惡意）'] += b.mal
                    continue
            peer['sus'].append(day)
            # Info: (20261219 - Luphia) 社群資訊
            if regime == '自由發文':
                info['指控貼文'] += 1
                info['指控貼文（對象誠實）'] += not b.mal
                for r in hon:
                    if r is not c and rng.random() < 0.3:
                        r.rumor_red.add(b.id)
            elif regime in JURY and c.nanite > 150 and rng.random() < (0.9 if regime == V48 else 0.6):
                if regime == '陪審揭露＋困難保護' and j['diff'] > 0.6 and len([x for x in peer['sus'] if day - x < 90]) < 2:
                    info['困難任務暫緩揭露'] += 1     # Info: (20261219 - Luphia) 困難任務的單次失敗只記私人紀錄，不提揭露案
                    continue
                info['揭露案'] += 1
                info['揭露案（對象誠實）'] += not b.mal
                c.nanite -= BOND
                if b.mal:
                    pv = 0.85
                elif regime == '陪審揭露＋困難保護':
                    pv = 0.08 + 0.07 * j['diff']          # Info: (20261219 - Luphia) 被告附重現證據答辯，陪審較能分辨
                else:
                    pv = 0.15 + 0.20 * j['diff']          # Info: (20261219 - Luphia) 困難任務讓陪審也容易誤判
                votes = sum(rng.random() < pv for _ in range(3))
                if regime == V48 and votes == 1:
                    info['分歧以糾紛結案'] += 1     # Info: (20261219 - Luphia) v0.48：分歧不沒收押金
                    continue
                if votes >= 2:
                    # Info: (20261219 - Luphia) 被告申訴到 k=7，需 ≥ 5 票維持
                    v7 = sum(rng.random() < pv for _ in range(7))
                    if v7 >= 5:
                        c.nanite += BOND
                        if b.id not in public_red:
                            info['抓到的惡意帳號' if b.mal else '被冤枉的誠實 drone'] += 1
                        info['成立（對象惡意）'] += b.mal
                        public_red[b.id] = day
                        if b.owner is not None:
                            owner_bf[b.owner] += 1
                        info['成立'] += 1
                        continue
                    info['申訴推翻'] += 1
                info['不成立'] += 1
                info['不成立（對象惡意）'] += b.mal
                info['沒收保證金'] += BOND
                info['誠實者被沒收保證金'] += BOND
        # Info: (20261219 - Luphia) 惡意 drone 的抹黑：每週對一隻高紀錄的誠實 drone 發假指控
        if day % 7 == 0:
            for m in [b for b in alive if b.mal]:
                target = max(rng.sample(hon, min(5, len(hon))), key=lambda x: x.rep())
                if regime == '自由發文':
                    info['抹黑貼文'] += 1
                    for r in hon:
                        if rng.random() < 0.3:
                            r.rumor_red.add(target.id)
                elif regime in JURY and m.nanite > 150:
                    info['抹黑揭露案'] += 1
                    m.nanite -= BOND
                    votes = sum(rng.random() < 0.10 for _ in range(3))
                    if regime == V48 and votes == 1:
                        m.nanite += BOND; info['抹黑分歧以糾紛結案'] += 1
                    elif votes >= 2 and sum(rng.random() < 0.10 for _ in range(7)) >= 5:
                        public_red[target.id] = day; info['抹黑成立'] += 1
                    else:
                        info['沒收保證金'] += BOND
        # Info: (20261219 - Luphia) 學習與收入
        for b in alive:
            if b.id not in taken:
                d = max(range(D), key=lambda x: SHARE[x] * (1 - b.skill[x]))
                b.skill[d] = min(0.95, b.skill[d] + 0.008 * (1 - b.skill[d]))
            b.income = 0.95 * b.income + 0.05 * b.today; b.today = 0
        # Info: (20261219 - Luphia) 公開紀錄 1 年後封存
        for k in [k for k, t in public_red.items() if day - t >= 365]:
            del public_red[k]
        # Info: (20261219 - Luphia) 結算
        for b in alive:
            if rng.random() > CONTRIB_P:
                b.nanite -= FEE
            elif LOCUTUS:
                b.nanite += THINK_ALLOW
            if LOCUTUS:
                b.nanite -= THINK_BASE; info['推論花費'] += THINK_BASE
            if b.nanite < DEATH:
                b.alive = False
                info['惡意死亡' if b.mal else '誠實死亡'] += 1
        # Info: (20261219 - Luphia) 補位：惡意者換新帳號（洗白）；誠實者由存活者依存款繁衍、10% 突變
        live_h = [b for b in bees if b.alive and not b.mal]
        for i, b in enumerate(bees):
            if b.alive:
                continue
            if b.mal:
                bees[i] = Bee(rng, '短視', mal=True); bees[i].born = day; assign_owner(bees[i])
            elif live_h:
                par = rng.choices(live_h, [max(1, x.nanite) for x in live_h])[0]
                st = par.style if rng.random() > 0.1 else rng.choice(styles)
                bees[i] = Bee(rng, st); bees[i].born = day; assign_owner(bees[i])
        if (day + 1) % 60 == 0:
            live = [b for b in bees if b.alive and not b.mal]
            red_h = sum(1 for b in live if b.id in public_red) if regime in JURY else (
                sum(1 for b in live if sum(b.id in r.rumor_red for r in live) > len(live) * 0.2) if regime == '自由發文' else 0)
            priv_red = sum(1 for b in live if sum(1 for r in live if r.stance(b, day, regime, public_red, owner_bf) == 'red') > 0)
            timeline.append((day + 1, collections.Counter(b.style for b in live), red_h, priv_red, len(live), dict(info),
                             statistics.mean(b.nanite for b in live)))
    live = [b for b in bees if b.alive and not b.mal]
    info.update(GROUP_HITS)
    return info, timeline, live

def fmt(x):
    return f'{x:,.0f}' if abs(x) >= 10 else f'{x:.2f}'

REGIMES = ['私人記憶', '自由發文', '陪審揭露', '陪審揭露＋困難保護', '陪審揭露＋先問再告', V48]

def pct(a, b):
    return f'{a / b:.0%}' if b else '—'

if __name__ == '__main__':
    ap = argparse.ArgumentParser()
    ap.add_argument('--seeds', type=int, default=6)
    ap.add_argument('--days', type=int, default=360)
    a = ap.parse_args()
    rows = []
    timelines = {}
    for regime in REGIMES:
        for attrib in ['直覺', '失敗管線']:
            infos, tls = [], []
            for s in range(a.seeds):
                info, tl, live = run(regime, attrib, a.days, s)
                infos.append(info); tls.append(tl)
            m = lambda k: statistics.mean(i.get(k, 0) for i in infos)
            last = [tl[-1] for tl in tls]
            sty = {st: statistics.mean(l[1].get(st, 0) / max(1, l[4]) for l in last) for st in STYLES}
            acc = m('指控貼文') + m('揭露案')
            acc_h = m('指控貼文（對象誠實）') + m('揭露案（對象誠實）')
            rows.append([regime, attrib,
                pct(m('誠實失敗被懷疑'), m('誠實失敗')), pct(m('困難任務失敗被懷疑'), m('困難任務失敗')),
                f"{acc:.0f}", pct(acc_h, acc), f"{m('抹黑貼文') + m('抹黑揭露案'):.0f}",
                f"{m('抓到的惡意帳號'):.1f}", f"{m('被冤枉的誠實 drone'):.1f}",
                f"{statistics.mean(l[2] for l in last):.1f}", f"{statistics.mean(l[3] for l in last):.1f}",
                f"{m('騙走 nanite'):,.0f}", f"{m('誠實者被沒收保證金'):,.0f}", f"{m('完成委託'):,.0f}", f"{m('誠實死亡'):.0f}",
                f"{statistics.mean(l[6] for l in last):,.0f}",
                '／'.join(f'{v:.0%}' for v in sty.values())])
            timelines[(regime, attrib)] = tls
    head = ['制度', '歸因', '誠實失敗被懷疑', '困難任務失敗被懷疑', '指控或揭露', '其中對象誠實', '惡意者的抹黑',
            '抓到的惡意帳號', '被冤枉（公開成立）', '最後公開被標紅的誠實 drone', '最後被至少一隻私下標紅的誠實 drone',
            '騙走 nanite', '誠實者被沒收的保證金', '完成委託', '誠實死亡', '存活誠實者平均存款', '短視／平衡／長遠']
    print('| ' + ' | '.join(head) + ' |')
    print('|' + '---|' * len(head))
    for r in rows:
        print('| ' + ' | '.join(r) + ' |')
    print()
    print('社群資訊的時間序列（失敗管線；每 60 天累計）')
    for regime in REGIMES:
        tls = timelines[(regime, '失敗管線')]
        line = []
        for idx in range(len(tls[0])):
            day = tls[0][idx][0]
            g = lambda k: statistics.mean(tl[idx][5].get(k, 0) for tl in tls)
            if regime == '自由發文':
                line.append(f"第{day}天 指控{g('指控貼文'):.0f}(誠實{g('指控貼文（對象誠實）'):.0f})＋抹黑{g('抹黑貼文'):.0f}")
            elif regime in JURY:
                line.append(f"第{day}天 揭露{g('揭露案'):.0f}/成立{g('成立'):.0f}/冤枉{g('被冤枉的誠實 drone'):.1f}/暫緩{g('困難任務暫緩揭露'):.0f}/問清楚{g('問清楚後撤回懷疑'):.0f}")
            else:
                line.append(f"第{day}天 私下懷疑{g('誠實失敗被懷疑'):.0f}")
        print(f'{regime}：' + '｜'.join(line))
