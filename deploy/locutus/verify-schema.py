# Info: (20270101 - Luphia) 透過 Strata 實際的請求與輸出路徑自檢。缺少 jsonschema 時會退化為僅接受任一物件。
import sys

sys.path.insert(0, "/opt/strata/terminal")
from serve.structured import StructuredOutputError, prepare_format, validated_json


def prepare(field):
    schema = {"type": "object", "properties": {"count": field}, "required": ["count"], "additionalProperties": False}
    _, validator = prepare_format(
        {"type": "json_schema", "json_schema": {"name": "probe", "strict": True, "schema": schema}},
        [{"role": "user", "content": "JSON"}],
    )
    return validator


def must_reject(validator, text):
    try:
        validated_json(text, validator, "stop")
    except StructuredOutputError:
        return
    raise SystemExit("Strata accepted output that violates the JSON Schema")


valid = prepare({"type": "integer"})
if validated_json('{"count":7}', valid, "stop") != '{"count":7}':
    raise SystemExit("Strata rejected a valid JSON object")
for example in ('{}', '{"count":"7"}', '{"count":7,"other":true}'):
    must_reject(valid, example)
must_reject(prepare({"type": "integer", "minimum": 9, "maximum": 3}), '{"count":7}')
try:
    prepare({"type": "not_a_type"})
except ValueError:
    pass
else:
    raise SystemExit("Strata accepted a malformed JSON Schema")

# Info: (20270101 - Luphia) 以兩個候選工具檢查 DSML 前綴，避免把只有一個候選的自動選擇誤判成強制指定。
if sys.argv[1:] == ["--deepseek"]:
    from serve.dsml import to_dsml_force
    from serve.frontend import forced_call

    tools = [{"type": "function", "function": {"name": name}} for name in ("first", "second")]
    required = to_dsml_force(forced_call("required", tools))
    named = to_dsml_force(forced_call(tools[1], tools))
    if not required or not required.endswith('invoke name="') or named != required + 'second">\n':
        raise SystemExit("Strata DeepSeek forced tool selection unavailable")
