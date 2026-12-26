# Info: (20261226 - Luphia) 以 Strata 自己的解析器確認 schema 真的生效，不能只驗證 import。
import sys
sys.path.insert(0, "/opt/strata/terminal")
from serve.structured import prepare_format

schema = {"type": "object", "properties": {"count": {"type": "integer"}}, "required": ["count"], "additionalProperties": False}
_, validator = prepare_format(
    {"type": "json_schema", "json_schema": {"name": "probe", "strict": True, "schema": schema}},
    [{"role": "user", "content": "JSON"}],
)
if not validator or not validator.is_valid({"count": 7}) or any(
    validator.is_valid(value) for value in ({}, {"count": "7"}, {"count": 7, "other": True})
):
    raise SystemExit("Strata JSON Schema validation failed")
