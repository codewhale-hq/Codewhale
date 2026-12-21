import json
import sys
from pathlib import Path

from jsonschema import Draft202012Validator
from jsonschema.exceptions import ValidationError

root = Path(sys.argv[1])
schemas = [
    json.loads((root / filename).read_text(encoding="utf-8"))
    for filename in (
        "atif-record.schema.json",
        "common-defs.schema.json",
        "canonical-actions.schema.json",
    )
]
try:
    from referencing import Registry, Resource

    registry = Registry().with_resources(
        (schema["$id"], Resource.from_contents(schema)) for schema in schemas
    )
    validator = Draft202012Validator(
        schemas[0],
        registry=registry,
        format_checker=Draft202012Validator.FORMAT_CHECKER,
    )
except ModuleNotFoundError:
    from jsonschema import RefResolver

    resolver = RefResolver.from_schema(
        schemas[0],
        store={schema["$id"]: schema for schema in schemas},
    )
    validator = Draft202012Validator(
        schemas[0],
        resolver=resolver,
        format_checker=Draft202012Validator.FORMAT_CHECKER,
    )
for number, line in enumerate(sys.stdin, 1):
    try:
        validator.validate(json.loads(line))
    except ValidationError as error:
        raise SystemExit(f"ATIF record {number}: {error}") from None
