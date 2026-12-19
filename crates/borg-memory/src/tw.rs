//! Info: (20261219 - Luphia)
//! 臺灣用語檢查（PLAN §3.5 `tw-term-check`，M3）：找出繁體中文裡的中國大陸用語，建議臺灣用法。
//! 對照表在 `tw-terms.txt`（只收誤報少的詞），基因組的 `knowledge/` 之後可以加上主人或社群的補充。

const TERMS: &str = include_str!("tw-terms.txt");

/// Info: (20261219 - Luphia) 一個發現：用語、建議、位置（字元索引）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub term: String,
    pub suggest: String,
    pub at: usize,
}

fn table() -> Vec<(&'static str, &'static str)> {
    let mut t: Vec<(&str, &str)> = TERMS
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .filter_map(|l| l.split_once('\t'))
        .collect();
    // Info: (20261219 - Luphia) 長詞先比（「打印機」先於「打印」）
    t.sort_by_key(|(a, _)| std::cmp::Reverse(a.chars().count()));
    t
}

/// Info: (20261219 - Luphia) 檢查文字；同一個詞重複出現只報第一次。程式碼區塊（``` 之間）與行內程式碼不檢查。
pub fn check(text: &str) -> Vec<Finding> {
    let mut masked: Vec<char> = text.chars().collect();
    // Info: (20261219 - Luphia) 遮掉程式碼
    let mut in_fence = false;
    let mut i = 0;
    let s: String = masked.iter().collect();
    for line in s.split_inclusive('\n') {
        let n = line.chars().count();
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            masked[i..i + n].iter_mut().for_each(|c| *c = ' ');
        } else if in_fence {
            masked[i..i + n].iter_mut().for_each(|c| *c = ' ');
        } else {
            let mut tick = false;
            for c in masked[i..i + n].iter_mut() {
                if *c == '`' {
                    tick = !tick;
                    *c = ' ';
                } else if tick {
                    *c = ' ';
                }
            }
        }
        i += n;
    }
    let mut out: Vec<Finding> = Vec::new();
    for (term, suggest) in table() {
        let t: Vec<char> = term.chars().collect();
        // Info: (20261219 - Luphia) 第一個沒有被更長的詞涵蓋的位置（「打印機」裡的「打印」不算）
        let covered = |at: usize| {
            out.iter()
                .any(|f| at >= f.at && at < f.at + f.term.chars().count())
        };
        let found = masked
            .windows(t.len())
            .enumerate()
            .find(|(at, w)| *w == t.as_slice() && !covered(*at))
            .map(|(at, _)| at);
        if let Some(at) = found {
            out.push(Finding {
                term: term.into(),
                suggest: suggest.into(),
                at,
            });
        }
    }
    out.sort_by_key(|f| f.at);
    out
}

/// Info: (20261219 - Luphia) 一行提醒，例如「用語：「視頻」→「影片」、「軟件」→「軟體」」；沒有發現時是 None。
pub fn hint(text: &str) -> Option<String> {
    let f = check(text);
    (!f.is_empty()).then(|| {
        format!(
            "臺灣用語提醒：{}",
            f.iter()
                .map(|f| format!("「{}」→「{}」", f.term, f.suggest))
                .collect::<Vec<_>>()
                .join("、")
        )
    })
}

/// Info: (20261219 - Luphia) 只出現在簡體中文的常用字（繁體寫法不同、且不是繁體也通用的字）。
pub const SIMPLIFIED_ONLY: &str = "这们个说时为国过对发会还进来动学经实现开关问题请让给认识语见观视点数据库线网络应该总结将与从样务业东车长马门风飞鱼鸟龙书买卖钱银铁错钟针编码页项预颜额显响险际陆阳阴阶队随隐难验输边运达远连选递适逻辑设计记讲论议许证评读谁调谈谢谱贝负贡财责贤败货质贩贪贫购贯贴贵贷贸费贺资赏赔赖赚赛赞赠赢赵轨转轮软轻载较辅辆辈辉辖辩辽迁违迟逊遗邮郑邻酱释钉钓钢钥钮钻铃铅铜铝铺链销锁锅锈锋锦键镇镜闪闭闯闲间闷闹闻阅阔阵陈隶雾静顶顺须顾顿领频颗饥饭饮饰饱饼馆驰驱驳驶驻驾骑骗骚鲁鲜鸡鸣鸭鸿麦黄齐齿龄龟爱罢笔宾补层产尝场处传带单当导灯敌电断吨夺尔儿丰妇复盖刚纲巩沟构刮柜汉护华划话怀坏欢环挥汇伙获击机积极级挤纪济继价坚监检简碱舰奖胶节洁紧仅尽惊竞旧举剧觉壳课垦恳块宽矿亏扩腊兰拦栏烂劳乐类离礼丽历厉励联练粮两疗猎临灵岭刘浏楼录驴虑乱罗萝妈满猫么梦弥觅绵庙灭亩钠纳脑恼内拟腻酿聂宁农浓诺欧鸥盘喷鹏飘苹凭泼岂启气弃汽牵签谦钳浅枪墙强抢桥窍亲顷穷琼区趋权劝确饶扰热荣锐润洒伞丧扫涩杀纱筛晒伤烧绍舍摄审婶渗声绳圣师湿诗势寿兽属术树帅双税丝饲耸诵颂诉肃虽岁孙损笋缩琐态摊滩叹汤烫涛讨腾誊体条厅听烃头图团颓蜕驮鸵椭洼袜弯湾顽万韦围伟伪纬卫稳窝乌污呜诬无芜牺习铣戏细虾峡侠狭吓纤衔县宪馅羡献乡详萧晓啸协胁谐写泻锌衅兴汹绣虚嘘叙绪续轩悬癣绚勋询寻驯训讯压鸦哑亚讶阉烟盐严阎艳厌砚彦谚鸯杨扬疡痒养腰摇尧遥窑谣药爷医铱颐仪蚁艺亿忆义诣谊译绎荫樱婴鹰缨莹萤营荧蝇颖哟拥痈咏优忧铀犹诱舆渔娱屿狱誉驭鸳渊辕园员圆缘愿约跃粤悦郧匀陨蕴酝晕韵杂灾攒暂赃脏凿枣灶择则泽贼扎轧铡闸诈斋债毡盏斩辗崭栈战绽张涨帐账胀蛰辙锗贞侦诊挣睁狰帧织职执纸挚掷帜终种肿众诌轴皱昼骤猪诸诛烛瞩嘱贮铸筑专砖桩装妆壮状锥赘坠缀谆浊兹渍踪综纵邹诅组";

/// Info: (20261219 - Luphia) 文字中的 CJK 字數與簡體專用字數。
pub fn cjk_counts(text: &str) -> (usize, usize) {
    let mut cjk = 0;
    let mut simp = 0;
    for c in text.chars() {
        if ('\u{4e00}'..='\u{9fff}').contains(&c) {
            cjk += 1;
            if SIMPLIFIED_ONLY.contains(c) {
                simp += 1;
            }
        }
    }
    (cjk, simp)
}

/// Info: (20261219 - Luphia) 出現的簡體專用字（依出現順序，不重複）。
pub fn simplified(text: &str) -> Vec<char> {
    let mut out = Vec::new();
    for c in text.chars() {
        if SIMPLIFIED_ONLY.contains(c) && !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mainland_terms_are_found_with_taiwan_suggestions() {
        let f = check("請把視頻上傳到服務器，再用打印機打印出來。");
        let terms: Vec<&str> = f.iter().map(|x| x.term.as_str()).collect();
        assert_eq!(terms, vec!["視頻", "服務器", "打印機", "打印"]);
        assert_eq!(f[0].suggest, "影片");
        assert_eq!(hint("影片已上傳到伺服器。"), None);
    }

    #[test]
    fn code_is_not_checked_and_each_term_is_reported_once() {
        let t = "設定預設值：\n```python\n# 默認 timeout\n```\n用 `默認值` 參數。默認是 30；默認不能改。";
        let f = check(t);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].term, "默認");
    }
}
