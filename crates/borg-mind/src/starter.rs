//! Info: (20261219 - Luphia)
//! 成熟期的入門練習（`kind: starter`；PLAN §5.2、§9.6.2；CHAIN.md §4.6）：種子附帶的題型，題目參數依帳戶與
//! 日期隨機產生，只在同一帳戶內去重。新 drone 第一天就能產生合格的單元，不需要前沿檢查；成熟期過後就必須
//! 找前沿或糾錯。
//!
//! 每個題型都是「寫一行 shell 指令」：答案是指令，檢查指令執行它並比對結果，所以答案要真的做對。

use borg_types::sha256;

/// Info: (20261219 - Luphia) 一題入門練習。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exercise {
    /// Info: (20261219 - Luphia) 題型名稱（同一題型每天只能交 1 個）。
    pub kind: &'static str,
    pub question: String,
    /// Info: (20261219 - Luphia) 單元的檢查指令（`{answer_file}` 是寫著答案的檔案）。
    pub check: String,
}

pub const TYPE: &str = "shell";
pub const DOMAIN: &str = "starter";
pub const LICENSE: &str = "CC0-1.0";

/// Info: (20261219 - Luphia) 帳戶 `account` 在第 `day` 天（Unix 秒 ÷ 86,400）的入門練習，每個題型一題。
pub fn exercises(account: &str, day: u64) -> Vec<Exercise> {
    let seed = |kind: &str| {
        let h =
            sha256(format!("borg-starter/1\0{}\0{day}\0{kind}", account.to_lowercase()).as_bytes());
        let mut n = [0u8; 8];
        n.copy_from_slice(&h.0[..8]);
        u64::from_be_bytes(n)
    };
    let pick = |s: u64, i: u32, lo: u64, hi: u64| lo + (s.rotate_left(i * 13) % (hi - lo + 1));
    let mut out = Vec::new();

    let s = seed("multiples");
    let (k, n) = (pick(s, 1, 3, 9), pick(s, 2, 40, 120));
    out.push(Exercise {
        kind: "multiples",
        question: format!(
            "寫一行 shell 指令，由小到大印出 1 到 {n} 之間所有 {k} 的倍數，每行一個。"
        ),
        check: format!("[ \"$(sh {{answer_file}})\" = \"$(seq {k} {k} {n})\" ]"),
    });

    let s = seed("sum");
    let n = pick(s, 1, 50, 5000);
    out.push(Exercise {
        kind: "sum",
        question: format!("寫一行 shell 指令，印出 1 到 {n} 所有整數的和（只印數字）。"),
        check: format!(
            "[ \"$(sh {{answer_file}} | tr -d '[:space:]')\" = \"{}\" ]",
            n * (n + 1) / 2
        ),
    });

    let s = seed("hex");
    let n = pick(s, 1, 4096, 1_048_575);
    out.push(Exercise {
        kind: "hex",
        question: format!("寫一行 shell 指令，把十進位的 {n} 轉成小寫十六進位印出（不加 0x）。"),
        check: format!("[ \"$(sh {{answer_file}} | tr -d '[:space:]')\" = \"{n:x}\" ]"),
    });

    const WORDS: [&str; 16] = [
        "tea", "rice", "bamboo", "river", "lantern", "harbor", "orchid", "typhoon", "temple",
        "noodle", "mango", "ferry", "mountain", "night", "market", "scooter",
    ];
    let s = seed("uniq");
    let words: Vec<&str> = (0..8)
        .map(|i| WORDS[(s.rotate_left(i * 7) % 10) as usize])
        .collect();
    let mut sorted = words.clone();
    sorted.sort();
    sorted.dedup();
    out.push(Exercise {
        kind: "uniq",
        question: format!(
            "寫一行 shell 指令，把這些單字去掉重複後依字母順序印出，每行一個：「{}」。",
            words.join(" ")
        ),
        check: format!("[ \"$(sh {{answer_file}})\" = \"{}\" ]", sorted.join("\n")),
    });

    let s = seed("reverse");
    let w: String = (0..6)
        .map(|i| {
            WORDS[(s.rotate_left(i * 11) % 16) as usize]
                .chars()
                .next()
                .unwrap_or('a')
        })
        .chain(format!("{}", pick(s, 3, 10, 99)).chars())
        .collect();
    out.push(Exercise {
        kind: "reverse",
        question: format!("寫一行 shell 指令，印出字串「{w}」反轉後的結果。"),
        check: format!(
            "[ \"$(sh {{answer_file}})\" = \"{}\" ]",
            w.chars().rev().collect::<String>()
        ),
    });
    out
}

/// Info: (20261219 - Luphia) 依題目找回今天的練習（題目要逐字相同）。
pub fn find(account: &str, day: u64, question: &str) -> Option<Exercise> {
    exercises(account, day)
        .into_iter()
        .find(|e| e.question.trim() == question.trim())
}

/// Info: (20261219 - Luphia) 主動議程的說明：今天的入門練習與送出方式。
pub fn brief(account: &str, day: u64) -> String {
    let list: Vec<String> = exercises(account, day)
        .iter()
        .map(|e| format!("- {}", e.question))
        .collect();
    format!(
        "成熟期的入門練習（每題 1 分，每天要 3 分）：\n{}\n每題寫成一個單元檔（標頭 type = \"{TYPE}\"、lang = \"zh-TW\"、domain = \"{DOMAIN}\"、kind = \"starter\"、license = \"{LICENSE}\"、verification 寫你怎麼驗證；本文 `## 問題` 逐字照抄題目、`## 答案` 只寫那一行指令），先在 shell 裡實際跑過確認結果，再以 tool contribute 送出。",
        list.join("\n")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn passes(e: &Exercise, answer: &str) -> bool {
        let dir =
            std::env::temp_dir().join(format!("borg-starter-{}-{}", std::process::id(), e.kind));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("answer.txt"), answer).unwrap();
        let ok = Command::new("sh")
            .arg("-c")
            .arg(e.check.replace("{answer_file}", "answer.txt"))
            .current_dir(&dir)
            .status()
            .unwrap()
            .success();
        let _ = std::fs::remove_dir_all(&dir);
        ok
    }

    #[test]
    fn exercises_depend_on_the_account_and_day_and_checks_need_a_working_command() {
        let a = exercises("0xaa", 20_000);
        assert_eq!(a.len(), 5);
        assert_eq!(a, exercises("0xAA", 20_000));
        assert_ne!(a, exercises("0xbb", 20_000));
        assert_ne!(a, exercises("0xaa", 20_001));
        assert_eq!(
            find("0xaa", 20_000, &format!(" {}\n", a[1].question)),
            Some(a[1].clone())
        );
        assert!(find("0xaa", 20_001, &a[1].question).is_none());
        // Info: (20261219 - Luphia) 題型模板鍵彼此不同（本機一天一個模板）
        let mut keys: Vec<String> = a
            .iter()
            .map(|e| crate::unit::template_key(&e.question))
            .collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), 5);
        // Info: (20261219 - Luphia) 正確的指令通過，錯的不通過
        for e in &a {
            let q = &e.question;
            let num = |after: &str| -> u64 {
                let i = q.find(after).unwrap() + after.len();
                q[i..]
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect::<String>()
                    .parse()
                    .unwrap()
            };
            let quoted = || {
                q.split('「')
                    .nth(1)
                    .unwrap()
                    .split('」')
                    .next()
                    .unwrap()
                    .to_owned()
            };
            let right = match e.kind {
                "multiples" => format!("seq {k} {k} {n}", k = num("之間所有 "), n = num("1 到 ")),
                "sum" => format!("seq {} | paste -sd+ - | bc", num("1 到 ")),
                "hex" => format!("printf '%x\\n' {}", num("十進位的 ")),
                "uniq" => format!("printf '%s\\n' {} | sort -u", quoted()),
                "reverse" => format!("printf '%s\\n' '{}' | rev", quoted()),
                _ => unreachable!(),
            };
            if e.kind == "sum"
                && Command::new("sh")
                    .arg("-c")
                    .arg("command -v bc")
                    .output()
                    .map(|o| o.stdout.is_empty())
                    .unwrap_or(true)
            {
                assert!(passes(
                    e,
                    &format!("echo $(( {n} * ({n} + 1) / 2 ))", n = num("1 到 "))
                ));
            } else {
                assert!(passes(e, &right), "{}: {right}", e.kind);
            }
            assert!(!passes(e, "echo 42"), "{}", e.kind);
        }
        assert!(brief("0xaa", 20_000).contains(&a[0].question));
    }
}
