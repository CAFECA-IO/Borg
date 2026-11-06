---
title: 資料庫備份
use_when: 要備份或還原 PostgreSQL 時
---
# 資料庫備份
每天 03:00 以 pg_dump 備份，壓縮後上傳到 S3 的 backups/ 目錄，保留 30 天。
