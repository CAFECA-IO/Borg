# -*- coding: utf-8 -*-
"""Borg M0 代理人模擬回歸測試（主計劃 v0.54 §13 M0）。

用法：
  python3 -m sim.regress            # 完整（約 35 秒）
  python3 -m sim.regress --quick    # 快速（種子減半、天數不變，門檻相同，約 20 秒）
  python3 -m sim.regress --json out.json

每個測試對應設計中的一條主張；門檻是設計要求，不是上一次的數字。
參數或規則改變時重跑：任何 FAIL 代表設計的主張在新參數下不再成立，必須調整參數或修改設計文件。
結束碼：全部通過 0，否則 1。
"""
import argparse, json, statistics, sys, time, collections
from . import foresight_sim as fs
from . import community_sim as cs

RESULTS = []

def check(tid, claim, value, op, threshold, ref):
    ok = {'<=': value <= threshold, '>=': value >= threshold, '<': value < threshold, '>': value > threshold, '==': value == threshold}[op]
    RESULTS.append(dict(id=tid, claim=claim, value=value, op=op, threshold=threshold, ok=ok, ref=ref))

def mean(xs):
    return statistics.mean(xs) if xs else 0.0

# Info: (20261219 - Luphia) ---------------------------------------------------------------- 參數不變式（v0.49）
# Info: (20261219 - Luphia) 鏈設計 §5.3 Params 的預設值（只列與模擬或不變式有關的項；倍數寫法與文件一致）
PARAMS = {
    'regen.fee': 48, 'regen.death': -144, 'regen.maturation': 14,
    'account.floor_decay': 28,
    'commission.deposit': 0.20,
}
PARAMS['account.min_balance'] = PARAMS['regen.maturation'] * PARAMS['regen.fee']
PARAMS['commission.free_below'] = 1 * PARAMS['regen.fee']
PARAMS['jury.bond'] = 1 * PARAMS['regen.fee']
# Info: (20261219 - Luphia) v0.51：設備的 drone 上限
PARAMS['device.drone_cap'] = 5
PARAMS['device.unlock_days'] = PARAMS['regen.maturation'] + PARAMS['account.floor_decay']
# Info: (20261219 - Luphia) v0.50：Locutus 按量計費。基本推論花費是假設值（M0 實測）；reward.think 依它推出
PARAMS['infer.base_cost'] = 0.5 * PARAMS['regen.fee']
PARAMS['reward.contrib_rate'] = 0.9                       # Info: (20261219 - Luphia) 校準用的達標率
PARAMS['reward.think'] = PARAMS['infer.base_cost'] / PARAMS['reward.contrib_rate']
PARAMS['reward.per_identity'] = PARAMS['regen.fee'] + PARAMS['reward.think']

def param_tests():
    P = PARAMS
    # Info: (20261219 - Luphia) v0.50：成熟期 drone 能帶走的獎勵 = 再生費部分 ＋ 思考津貼扣掉實際的推論花費（付給 Locutus 的款項延到下限歸 0 後才兌付，同一主人的 Locutus 不能收）
    maturation_reward = P['regen.maturation'] * (P['regen.fee'] + max(0, P['reward.think'] - P['infer.base_cost']))
    decay_fees = P['account.floor_decay'] * P['regen.fee']
    check('P-01', '轉出下限遞減期間的再生費 > 成熟期獎勵（大量登記、領走成熟期獎勵沒有套利空間）', decay_fees / maturation_reward, '>', 1.0, '主 §5.2；鏈 §4.8')
    check('P-02', '轉出下限期間至少有一種免保證金的委託（`commission.free_below` > 0）', P['commission.free_below'], '>', 0, '鏈 §5.3；C-13')
    sim_vals = {'regen.fee': cs.FEE, 'regen.death': cs.DEATH, 'regen.maturation': cs.NEWBORN, 'account.floor_decay': cs.DECAY,
                'account.min_balance': cs.FLOOR0, 'commission.free_below': cs.FREE_BELOW, 'jury.bond': cs.BOND,
                'commission.deposit': cs.DEP['green'], 'infer.base_cost': cs.THINK_BASE, 'reward.think': cs.THINK_ALLOW,
                'reward.contrib_rate': cs.CONTRIB_P}
    fs_vals = {'regen.fee': fs.FEE, 'regen.death': fs.DEATH, 'infer.base_cost': fs.THINK_BASE, 'reward.think': fs.THINK_ALLOW,
               'reward.contrib_rate': fs.CONTRIB_P}
    diff = [k for k, v in list(sim_vals.items()) + list(fs_vals.items()) if v != P[k]]
    check('P-03', '兩支模擬使用的參數與 Params 預設一致（不一致的項數）', len(diff), '==', 0, '鏈 §5.3')
    check('P-04', 'v0.50：思考津貼 × 達標率 ≥ 基本推論花費（只做基本貢獻的 drone，期望淨收益不為負）', P['reward.think'] * P['reward.contrib_rate'] - P['infer.base_cost'], '>=', 0, '鏈 §5.3 reward.think')
    check('P-05', 'v0.51：設備解鎖新名額的觀察期 ≥ 成熟期 ＋ 轉出下限遞減期（第一批 drone 撐過下限前不能擴張）', P['device.unlock_days'] - (P['regen.maturation'] + P['account.floor_decay']), '>=', 0, 'DRONE §3')
    return dict(params=P, mismatched=diff, decay_over_maturation=decay_fees / maturation_reward)

# Info: (20261219 - Luphia) ---------------------------------------------------------------- 遠期想像
def foresight_tests(seeds, days):
    fs.PRICE_MODE = 'fixed'
    fs.DEPOSIT, fs.REP_POW = PARAMS['commission.deposit'], 6          # Info: (20261219 - Luphia) v0.48：設計的保證金預設 20%；委託方很看紀錄（敏感度 6）
    res = {}
    for st in fs.STYLES:
        res[st] = [fs.summarize(fs.run({st: 60}, days, s)[0]) for s in range(seeds)]
    surv = {st: mean([r['存活率'] for r in res[st]]) for st in res}
    learn = {st: mean([r['刻意學習天數'] for r in res[st]]) for st in res}
    fail = {st: mean([r['失敗率'] for r in res[st]]) for st in res}
    check('F-01', '長遠風格的存活率不低於短視（耐心 30 天）', surv['長遠'] - surv['短視'], '>=', -0.02, 'FORESIGHT §2；SIM-foresight')
    check('F-02', '長遠風格刻意學習的天數至少是短視的 2 倍（為長期放棄短期）', learn['長遠'] / max(0.1, learn['短視']), '>=', 2.0, '主 §6.6')
    check('F-03', '長遠風格的委託失敗率不高於短視', fail['長遠'] - fail['短視'], '<=', 0.01, '主 §6.6')
    # Info: (20261219 - Luphia) 耐心下限的依據：14 天的短視明顯吃虧
    saved = dict(fs.STYLES)
    fs.STYLES = {'極短視': (14, 14, 20), '平衡': saved['平衡']}
    s14 = mean([fs.summarize(fs.run({'極短視': 60}, days, s)[0])['存活率'] for s in range(seeds)])
    s60 = mean([fs.summarize(fs.run({'平衡': 60}, days, s)[0])['存活率'] for s in range(seeds)])
    fs.STYLES = saved
    check('F-04', '耐心 14 天的存活率比 60 天低至少 3 個百分點（支持把下限設為 30 天）', s60 - s14, '>=', 0.03, '主 §6.2；SIM-foresight')
    # Info: (20261219 - Luphia) 混合群體的演化
    shares = []
    for s in range(seeds):
        _, log = fs.run({st: 30 for st in fs.STYLES}, days * 2, s, evolve=True)
        cnt = log[-1][1]; tot = sum(cnt.values()) or 1
        shares.append(cnt.get('短視', 0) / tot)
    check('F-05', f'混合群體運行 {days*2} 天後，短視的比例不高於初始的 1/3', mean(shares), '<=', 0.34, 'SIM-foresight 實驗二')
    # Info: (20261219 - Luphia) v0.50：與不收推論費相比，平衡風格的存活率
    fs.LOCUTUS = False
    s_nolo = mean([fs.summarize(fs.run({'平衡': 60}, days, s)[0])['存活率'] for s in range(seeds)])
    fs.LOCUTUS = True
    check('L-03', 'v0.50：按量計費後，平衡風格的存活率下降不超過 10 個百分點（推論成本預算之內）', s_nolo - surv['平衡'], '<=', 0.10, 'LOCUTUS §5')
    # Info: (20261219 - Luphia) v0.53：前綴快取的餘裕：未快取的成本達預算 2 倍時，套用預設快取假設後仍在 L-03 的門檻內
    m_ = fs.cache_mult()
    saved_j, saved_l = fs.INFER_JOB, fs.LEARN_COST
    fs.INFER_JOB, fs.LEARN_COST = 2 * saved_j * m_, 2 * saved_l * m_
    s_cache = mean([fs.summarize(fs.run({'平衡': 60}, days, s)[0])['存活率'] for s in range(seeds)])
    fs.INFER_JOB, fs.LEARN_COST = saved_j, saved_l
    check('L-04', f'v0.53：未快取的推論成本為預算 2 倍時，套用前綴快取（成本 × {m_:.2f}）後，平衡風格的存活率下降仍不超過 10 個百分點', s_nolo - s_cache, '<=', 0.10, 'LOCUTUS §3、§5')
    # Info: (20261219 - Luphia) v0.54：任務中途放棄。30% 的委託在中途發現比預估困難；繼續做的額外花費取 2 倍與 6 倍推論花費兩種情境
    fs.MIDWAY_P = 0.3
    mid = {}
    for em in (2.0, 6.0):
        fs.EXTRA_MULT = em
        for st in ('finish', 'fixed', 'value'):
            fs.ABANDON = st
            mid[(em, st)] = mean([fs.summarize(fs.run({'平衡': 60}, days, s)[0])['存活率'] for s in range(seeds)])
    fs.MIDWAY_P, fs.EXTRA_MULT, fs.ABANDON = 0.0, 2.0, 'value'
    gap = min(mid[(em, 'value')] - max(mid[(em, 'finish')], mid[(em, 'fixed')]) for em in (2.0, 6.0))
    check('F-07', 'v0.54：依 V(繼續) 中途放棄的存活率，不低於「做到底」與「固定上限一律放棄」中較好者 2 個百分點以上（兩種繼續成本都要成立）', gap, '>=', -0.02, '主 §6.1 任務自檢')
    # Info: (20261219 - Luphia) 固定種子價格是否仍接近估計模式（種子價格的校準依據）
    fs.PRICE_MODE = 'estimate'
    est = {st: mean([fs.summarize(fs.run({st: 60}, days, s)[0])['刻意學習天數'] for s in range(seeds)]) for st in ('短視', '長遠')}
    fs.PRICE_MODE = 'fixed'
    r_fixed = learn['長遠'] / max(0.1, learn['短視']); r_est = est['長遠'] / max(0.1, est['短視'])
    check('F-06', '三種存量都用固定種子價格時，學習天數比與估計模式相差不超過 25%（種子價格仍然校準）', abs(r_fixed / r_est - 1), '<=', 0.25, '主 §6.6；鏈 §5.3 foresight.prices')
    fs.DEPOSIT, fs.REP_POW = 0.10, 4
    return dict(survival=surv, learn_days=learn, fail_rate=fail, survival_14d=s14, survival_60d=s60, short_share=mean(shares), survival_balanced_no_locutus=s_nolo, survival_balanced_2x_cached=s_cache, midway={f'{k[0]:g}x-{k[1]}': v for k, v in mid.items()}, learn_ratio_fixed=r_fixed, learn_ratio_estimate=r_est)

# Info: (20261219 - Luphia) ---------------------------------------------------------------- 社群資訊（v0.48）
def community_tests(seeds, days):
    def runs(regime, attrib):
        return [cs.run(regime, attrib, days, s) for s in range(seeds)]
    def m(rs, k):
        return mean([r[0].get(k, 0) for r in rs])
    def ratio(rs, a, b):
        return m(rs, a) / max(1e-9, m(rs, b))
    priv_n = runs('私人記憶', '直覺')
    priv_p = runs('私人記憶', '失敗管線')
    free_n = runs('自由發文', '直覺')
    jury_n = runs('陪審揭露', '直覺')
    jury_p = runs('陪審揭露', '失敗管線')
    v48 = runs(cs.V48, '失敗管線')
    saved = cs.FLOOR0
    cs.FLOOR0 = 0
    nofloor = runs('私人記憶', '失敗管線')
    cs.FLOOR0 = saved
    out = {}
    out['misattr_naive'] = ratio(priv_n, '誠實失敗被懷疑', '誠實失敗')
    out['misattr_pipeline'] = ratio(priv_p, '誠實失敗被懷疑', '誠實失敗')
    out['misattr_pipeline_hard'] = ratio(priv_p, '困難任務失敗被懷疑', '困難任務失敗')
    check('C-01', '失敗管線把誠實失敗被懷疑為惡意的比例壓在 10% 以下', out['misattr_pipeline'], '<=', 0.10, '主 §9.7.9')
    check('C-02', '困難任務的誤判也在 15% 以下', out['misattr_pipeline_hard'], '<=', 0.15, '主 §9.7.9')
    check('C-03', '失敗管線的誤判不到直覺判斷的一半', out['misattr_pipeline'] / max(1e-9, out['misattr_naive']), '<=', 0.5, '主 §9.7.9')
    acc = m(v48, '揭露案'); acc_h = m(v48, '揭露案（對象誠實）')
    out['v48_cases'] = acc
    out['v48_false_target'] = acc_h / max(1e-9, acc)            # Info: (20261219 - Luphia) 參考值：隨惡意者的多寡變動，不當門檻
    out['v48_honest_claims'] = acc_h; out['noask_honest_claims'] = m(jury_p, '揭露案（對象誠實）')
    check('C-04', 'v0.48：先問再告讓對誠實 drone 提出的 bad_faith 主張，降到沒有先問時的 50% 以下（同樣用失敗管線）', acc_h / max(1e-9, out['noask_honest_claims']), '<=', 0.50, '主 §9.7.9')
    out['wrongful'] = m(v48, '被冤枉的誠實 drone')
    check('C-05', 'v0.48：冤枉成立平均每次運行 ≤ 0.5 件（自動升級 k=7）', out['wrongful'], '<=', 0.5, '鏈 §4.10')
    out['bond_v48'] = m(v48, '誠實者被沒收保證金'); out['bond_naive'] = m(jury_n, '誠實者被沒收保證金')
    check('C-06', 'v0.48：誠實者被沒收的押金降到直覺揭露的 25% 以下', out['bond_v48'] / max(1e-9, out['bond_naive']), '<=', 0.25, '鏈 §4.10')
    out['smear_upheld'] = mean([r[0].get('抹黑成立', 0) for r in jury_n + v48])
    check('C-07', '惡意者的抹黑主張沒有成立', out['smear_upheld'], '<=', 0.1, '鏈 §4.10')
    out['caught'] = m(v48, '抓到的惡意帳號')
    check('C-08', 'v0.48：仍能抓到惡意帳號（每次運行 ≥ 5 個，含洗白後的新帳號）', out['caught'], '>=', 5, '主 §9.7.9')
    loss = [r[0].get('騙走 nanite', 0) / max(1, r[0].get('交易額', 0)) for r in priv_p + v48]
    out['scam_share'] = max(loss)
    check('C-09', '詐騙損失壓在交易額的 1.5% 以下（每次運行的最大值）', out['scam_share'], '<=', 0.015, '主 §6.5')
    fa = m(free_n, '指控貼文'); fh = m(free_n, '指控貼文（對象誠實）')
    out['free_false_share'] = fh / max(1e-9, fa)
    red = mean([r[1][-1][2] / max(1, r[1][-1][4]) for r in free_n])
    out['free_red_share'] = red
    check('C-10', '對照組：自由指控時，指向誠實 drone 的指控 ≥ 50%（若不再成立，需重新評估禁令的理由）', out['free_false_share'], '>=', 0.5, 'Hive §2.6')
    check('C-11', '對照組：自由指控時，被相當比例讀者標紅的誠實 drone ≥ 50%', red, '>=', 0.5, 'Hive §2.6')
    out['jobs_free'] = m(free_n, '完成委託'); out['jobs_priv'] = m(priv_n, '完成委託')
    check('C-12', '對照組：自由指控讓完成的委託至少減少 5%', 1 - out['jobs_free'] / max(1, out['jobs_priv']), '>=', 0.05, 'SIM-community')
    out['jobs_floor'] = m(priv_p, '完成委託'); out['jobs_nofloor'] = m(nofloor, '完成委託')
    out['deaths_floor'] = m(priv_p, '誠實死亡'); out['deaths_nofloor'] = m(nofloor, '誠實死亡')
    check('C-13', 'H1：轉出下限（成熟期後 28 天降為 0）＋小單免保證金，完成的委託不低於沒有下限時的 90%', out['jobs_floor'] / max(1, out['jobs_nofloor']), '>=', 0.90, '主 §5.1；鏈 §4.8')
    # Info: (20261219 - Luphia) v0.50：Locutus 按量計費（推論成本預算：委託 2%、刻意學習一天 1/48 期再生費）
    cs.LOCUTUS = False; nolo = runs(cs.V48, '失敗管線'); cs.LOCUTUS = True
    out['deaths_locutus'] = m(v48, '誠實死亡'); out['deaths_nolocutus'] = m(nolo, '誠實死亡')
    out['jobs_locutus'] = m(v48, '完成委託'); out['jobs_nolocutus'] = m(nolo, '完成委託')
    check('L-01', 'v0.50：按量計費後，誠實 drone 的死亡不超過不收推論費時的 1.25 倍', out['deaths_locutus'] / max(1, out['deaths_nolocutus']), '<=', 1.25, 'LOCUTUS §5')
    check('L-02', 'v0.50：按量計費後，完成的委託不低於不收推論費時的 90%', out['jobs_locutus'] / max(1, out['jobs_nolocutus']), '>=', 0.90, 'LOCUTUS §5')
    out['group_honest'] = m(v48, '群組規則（對象誠實）')
    check('C-14', 'H3：同主人群組規則沒有讓任何誠實 drone 變黃（無主 drone 各自一組）', out['group_honest'], '==', 0, '主 §6.5')
    return out

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--quick', action='store_true')
    ap.add_argument('--json')
    a = ap.parse_args()
    seeds, fdays, cdays = (3, 180, 360) if a.quick else (6, 180, 360)   # Info: (20261219 - Luphia) 效果需要時間累積，quick 只減少種子、不縮短天數
    t0 = time.time()
    detail = {'params': param_tests(), 'foresight': foresight_tests(seeds, fdays), 'community': community_tests(seeds, cdays)}
    dt = time.time() - t0
    w = max(len(r['claim']) for r in RESULTS)
    print(f'Borg M0 代理人模擬回歸測試｜{"quick" if a.quick else "full"}｜種子 {seeds}｜{dt:.0f} 秒')
    for r in RESULTS:
        v = r['value']; vs = f'{v:.3f}' if isinstance(v, float) else str(v)
        print(f"{'PASS' if r['ok'] else 'FAIL'}  {r['id']}  {r['claim']}  實測 {vs} {r['op']} {r['threshold']}  〔{r['ref']}〕")
    n_fail = sum(not r['ok'] for r in RESULTS)
    print(f'結果：{len(RESULTS) - n_fail}/{len(RESULTS)} 通過')
    if a.json:
        with open(a.json, 'w', encoding='utf-8') as f:
            json.dump({'mode': 'quick' if a.quick else 'full', 'seeds': seeds, 'seconds': round(dt), 'results': RESULTS, 'detail': detail}, f, ensure_ascii=False, indent=2, default=float)
    sys.exit(1 if n_fail else 0)

if __name__ == '__main__':
    main()
