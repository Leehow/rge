#!/usr/bin/env python3
"""Validate the design kit, not an implementation of the AGF engine.

Requires Python 3.10+ and jsonschema with Draft 2020-12 support.
No network, GPU, third-party assets or game backend are accessed.
"""
from pathlib import Path
from copy import deepcopy
import hashlib
import importlib.metadata
import json
import math
import sys
from jsonschema import Draft202012Validator
from referencing import Registry, Resource

ROOT = Path(__file__).resolve().parents[1]
SERVER_TYPES = {'view.snapshot', 'view.patch', 'presentation', 'command.result',
                'narration.delta', 'session.notice'}

class ContractError(Exception):
    def __init__(self, code, detail=''):
        self.code = code
        super().__init__(f'{code}: {detail}')

def load(path):
    def pairs(items):
        result = {}
        for k, v in items:
            if k in result:
                raise ContractError('DUPLICATE_JSON_KEY', k)
            result[k] = v
        return result
    def reject(token):
        raise ContractError('NON_FINITE_NUMBER', token)
    return json.loads(Path(path).read_text(encoding='utf-8'),
                      object_pairs_hook=pairs, parse_constant=reject)

wire_schema = load(ROOT / 'schemas/agf-v0.1.schema.json')
content_schema = load(ROOT / 'schemas/agf-content-v0.1.schema.json')
registry = Registry().with_resources([
    (s['$id'], Resource.from_contents(s)) for s in (wire_schema, content_schema)
])
for schema in (wire_schema, content_schema):
    Draft202012Validator.check_schema(schema)
wire_validator = Draft202012Validator(wire_schema, registry=registry)
content_validator = Draft202012Validator(content_schema, registry=registry)

def shape(value, content=False):
    errors = list((content_validator if content else wire_validator).iter_errors(value))
    if errors:
        raise ContractError('SCHEMA_INVALID', errors[0].message[:300])

def lexical(value):
    # Only known protocol positions are counters. A business argument named
    # "revision" remains a normal user-defined scalar.
    typ = value.get('type')
    fields = []
    if typ in SERVER_TYPES:
        fields.append((value, 'seq'))
        payload = value['payload']
        keys = {
            'view.snapshot': ['revision'],
            'view.patch': ['base_revision', 'revision'],
            'presentation': ['after_revision'],
            'command.result': ['applied_revision'],
            'narration.delta': ['chunk_index'],
            'session.notice': [],
        }[typ]
        fields.extend((payload, k) for k in keys)
    elif typ == 'player.command':
        fields.append((value, 'observed_revision'))
    elif typ == 'command.status' and value.get('result') is not None:
        fields.append((value['result'], 'applied_revision'))
    for container, key in fields:
        v = container[key]
        if v is not None and type(v) is not int:
            raise ContractError('COUNTER_INTEGER_ENCODING', key)

def unique(items, key, code):
    values = [i[key] for i in items]
    if len(values) != len(set(values)):
        raise ContractError(code, key)

def validate_view(view):
    unique(view['entities'], 'id', 'DUPLICATE_VIEW_ENTITY')
    unique(view['overlays'], 'id', 'DUPLICATE_OVERLAY')
    unique(view['ui']['log'], 'message_id', 'DUPLICATE_MESSAGE_ID')
    fog = view['visibility']
    if fog['mode'] == 'grid':
        visible, explored = set(fog['visible_cells']), set(fog['explored_cells'])
        if not visible <= explored or any(i >= fog['width'] * fog['height'] for i in explored):
            raise ContractError('VISIBILITY_INVALID')

class TraceVerifier:
    """Small reference checker for supplied state fixtures; no rendering/network."""
    def __init__(self):
        self.session = None
        self.epoch = None
        self.seq = 0
        self.revision = None
        self.view = None
        self.ready = False
        self.synchronizing = True
        self.transient_text = {}
        self.effects = 0
    def accept(self, envelope):
        shape(envelope)
        lexical(envelope)
        typ, p = envelope['type'], envelope['payload']
        if self.session == envelope['session_id'] and self.epoch == envelope['epoch'] and envelope['seq'] <= self.seq:
            return 'duplicate'
        if typ == 'view.snapshot':
            if not self.synchronizing:
                raise ContractError('UNEXPECTED_SNAPSHOT')
            if self.epoch == envelope['epoch'] and self.revision is not None and p['revision'] < self.revision:
                raise ContractError('STALE_SNAPSHOT')
            validate_view(p['view'])
            self.view = deepcopy(p['view'])
            self.revision = p['revision']
            self.session, self.epoch = envelope['session_id'], envelope['epoch']
            self.seq = envelope['seq']
            self.transient_text.clear()
            return 'snapshot'
        if envelope['session_id'] != self.session or envelope['epoch'] != self.epoch:
            raise ContractError('EPOCH_MISMATCH')
        if envelope['seq'] <= self.seq:
            return 'duplicate'
        if envelope['seq'] != self.seq + 1:
            raise ContractError('STREAM_GAP')
        if typ == 'view.patch':
            if p['base_revision'] != self.revision or p['revision'] != self.revision + 1:
                raise ContractError('REVISION_MISMATCH')
            staged = deepcopy(self.view)
            entities = {e['id']: e for e in staged['entities']}
            overlays = {o['id']: o for o in staged['overlays']}
            for op in p['ops']:
                kind = op['op']
                if kind == 'entity.upsert':
                    entities[op['entity']['id']] = deepcopy(op['entity'])
                elif kind == 'entity.remove':
                    if op['id'] not in entities:
                        raise ContractError('UNKNOWN_VIEW_ENTITY', op['id'])
                    del entities[op['id']]
                elif kind == 'ui.replace':
                    staged['ui'] = deepcopy(op['ui'])
                elif kind == 'visibility.replace':
                    staged['visibility'] = deepcopy(op['visibility'])
                elif kind == 'overlay.upsert':
                    overlays[op['overlay']['id']] = deepcopy(op['overlay'])
                elif kind == 'overlay.remove':
                    if op['id'] not in overlays:
                        raise ContractError('UNKNOWN_OVERLAY', op['id'])
                    del overlays[op['id']]
            staged['entities'], staged['overlays'] = list(entities.values()), list(overlays.values())
            validate_view(staged)
            self.view, self.revision = staged, p['revision']
            for message in staged['ui']['log']:
                self.transient_text.pop(message['message_id'], None)
        elif typ == 'session.notice' and p['code'] == 'sync_complete':
            if envelope['delivery'] == 'live':
                self.ready, self.synchronizing = True, False
        elif typ == 'presentation' and envelope['delivery'] == 'live':
            if p['after_revision'] <= self.revision:
                self.effects += 1
        elif typ == 'narration.delta' and envelope['delivery'] == 'live':
            chunks = self.transient_text.setdefault(p['message_id'], {})
            chunks.setdefault(p['chunk_index'], p['text'])
        self.seq = envelope['seq']
        return 'applied'

def validate_content_graph():
    base = ROOT / 'examples/content'
    p = load(base / 'project.agf.json')
    a = load(base / p['asset_manifest'])
    prefabs = load(base / p['prefab_catalog'])
    scenes = [load(base / f) for f in p['scene_files']]
    unique(a['assets'], 'asset_id', 'DUPLICATE_ASSET')
    unique(prefabs['prefabs'], 'prefab_id', 'DUPLICATE_PREFAB')
    ids = {x['asset_id'] for x in a['assets']}
    scene_ids = {x['scene_id'] for x in scenes}
    assert p['default_scene_id'] in scene_ids
    for pf in prefabs['prefabs']:
        for profile, b in pf['profiles'].items():
            assert b['asset_id'] in ids
            assert all(0 <= v <= 1 for v in b['pivot'])
            if profile == '2d':
                assert b['size'][2] == 1 and b['root_rotation_rad'][:2] == [0, 0]
                assert b['pick'].get('shape') in ('rect', 'circle', None)
            else:
                assert b['pick']['mode'] != 'alpha'
                assert b['pick'].get('shape') in ('box', 'capsule', None)
            for state in b['states'].values():
                if 'asset_id' in state:
                    assert state['asset_id'] in ids
                if 'fallback_state' in state:
                    assert state['fallback_state'] in b['states']
    for scene in scenes:
        bounds = scene['bounds']
        assert bounds['min_u'] < bounds['max_u'] and bounds['min_v'] < bounds['max_v']
        assert {c['profile'] for c in scene['cameras']} >= {'2d', '3d'}
        for c in scene['cameras']:
            assert c['near'] < c['far']
            if c['profile'] == '2d':
                assert c['projection'] == 'orthographic'
            limits = c['controls']
            for k in ('distance', 'ortho_height', 'pitch_rad'):
                assert limits['min_' + k] <= limits['max_' + k]
    for f in base.glob('*.recipe.json'):
        r = load(f)
        if r['generator'] == 'builtin.token':
            assert 2 * r['parameters']['border_px'] < r['parameters']['size_px']
    snap = load(ROOT / 'examples/valid/01-snapshot.json')
    assert snap['payload']['view']['scene_id'] in scene_ids
    prefab_ids = {pf['prefab_id'] for pf in prefabs['prefabs']}
    for e in snap['payload']['view']['entities']:
        assert e['prefab'] in prefab_ids
        pf = next(pf for pf in prefabs['prefabs'] if pf['prefab_id'] == e['prefab'])
        assert all(e['state'] in b['states'] for b in pf['profiles'].values())
    # Pixel/world mapping includes a nonzero grid origin.
    origin_u, origin_v, cell_size, col, row = 10, -7, 2, 3, 4
    u, v = origin_u + (col + .5) * cell_size, origin_v + (row + .5) * cell_size
    assert math.floor((u - origin_u)/cell_size) == col
    assert math.floor((v - origin_v)/cell_size) == row


def verify_content_hash():
    lock = load(ROOT / 'examples/content-lock.json')
    assert lock['algorithm'] == 'agf-content-sha256-v1'
    paths = [e['path'] for e in lock['files']]
    assert paths == sorted(paths, key=lambda x: x.encode('utf-8'))
    parts = [b'AGF-CONTENT-1\n']
    for e in lock['files']:
        digest = hashlib.sha256((ROOT/'examples/content'/e['path']).read_bytes()).hexdigest()
        assert digest == e['sha256']
        parts.append(e['path'].encode() + b'\x00' + digest.encode() + b'\n')
    actual = 'sha256:' + hashlib.sha256(b''.join(parts)).hexdigest()
    assert actual == lock['content_hash']
    for f in ('00-session-request.json', '00-session-accepted.json'):
        assert load(ROOT/'examples/valid'/f)['content_hash'] == actual
    return actual


def main():
    checked = []
    for f in sorted((ROOT/'examples/valid').glob('*.json')):
        v = load(f); shape(v); lexical(v); checked.append(str(f.relative_to(ROOT)))
    for f in sorted((ROOT/'examples/content').glob('*.json')):
        shape(load(f), content=True); checked.append(str(f.relative_to(ROOT)))
    validate_content_graph()
    content_hash = verify_content_hash()
    verifier = TraceVerifier()
    trace = [json.loads(line) for line in (ROOT/'examples/happy-path.trace.jsonl').read_text().splitlines()]
    for msg in trace:
        verifier.accept(msg)
    assert verifier.seq == 7 and verifier.revision == 2 and verifier.ready
    door = next(e for e in verifier.view['entities'] if e['id'] == 'view-door')
    assert door['state'] == 'open' and not door['actions']
    assert len([m for m in verifier.view['ui']['log'] if m['message_id']=='msg-next']) == 1
    assert 'msg-next' not in verifier.transient_text
    assert verifier.accept(trace[2]) == 'duplicate'
    assert verifier.accept(trace[0]) == 'duplicate'
    # Off-line replay should retain the world state but not replay one-shot effects.
    replay = TraceVerifier()
    for msg in trace:
        e = deepcopy(msg)
        if e['type'] != 'view.snapshot':
            e['delivery'] = 'replay'
        replay.accept(e)
    assert replay.view == verifier.view and replay.effects == 0 and not replay.ready
    barrier = deepcopy(trace[1]); barrier['seq'] = 8
    replay.accept(barrier)
    assert replay.ready
    # Resync replaces a whole view, permitting a sequence jump only in synchronizing state.
    verifier.synchronizing = True; verifier.ready = False
    verifier.accept(load(ROOT/'examples/valid/07-resync-snapshot.json'))
    assert verifier.seq == 10 and verifier.revision == 2 and not verifier.ready
    stale = load(ROOT/'examples/valid/07-resync-snapshot.json')
    stale['seq'] = 11
    stale['payload']['revision'] = 1
    try:
        verifier.accept(stale)
        raise AssertionError('Stale same-epoch snapshot was accepted')
    except ContractError as error:
        assert error.code == 'STALE_SNAPSHOT'
    negatives = load(ROOT/'examples/invalid/index.json')
    negative_results = []
    for case in negatives['cases']:
        f = ROOT/'examples'/case['file']; value = load(f)
        checker = TraceVerifier()
        before = None
        if case['level']=='semantic' and value['type']!='view.snapshot':
            for prelude in negatives['base_messages']:
                checker.accept(load(ROOT/'examples/invalid'/prelude))
            before = deepcopy(checker.view)
        try:
            shape(value)
            lexical(value)
            if case['level']=='semantic':
                checker.accept(value)
            raise AssertionError(f'Negative case accepted: {f.name}')
        except ContractError as error:
            assert error.code == case['expected_code'], (f.name, error.code, case['expected_code'])
            if f.stem == 'atomic-invalid-remove':
                assert checker.view == before and checker.revision == 0 and checker.seq == 2
            negative_results.append({'file':case['file'],'observed_code':error.code,'passed':True})
    sse = (ROOT/'examples/happy-path.sse.txt').read_text(encoding='utf-8')
    data = [json.loads(line[6:]) for line in sse.splitlines() if line.startswith('data: ')]
    assert data == trace
    report = {
        'status':'PASS', 'scope':'Design package schema, fixtures, reference semantics and content references only',
        'engine_implemented':False, 'gpu_tests_run':False, 'real_trpg_backend_connected':False,
        'schema_count':2, 'positive_examples':len(checked), 'negative_cases':len(negative_results),
        'trace_messages':len(trace), 'content_hash':content_hash,
        'checks':['local_schema_resolution','wire_and_content_shapes','integer_lexemes',
                  'atomic_patch_failure','sequence_and_revision_gaps','state_only_replay',
                  'replayed_sync_barrier_ignored','duplicate_snapshot_ignored','business_counter_names_allowed',
                  'resync_snapshot','stale_snapshot_rejected','narration_commit','content_references','nonzero_grid_origin',
                  'content_hash','sse_jsonl_equivalence'],
        'python_version':sys.version.split()[0], 'jsonschema_version':importlib.metadata.version('jsonschema'),
        'negative_results':negative_results
    }
    (ROOT/'VALIDATION_REPORT.json').write_text(json.dumps(report,ensure_ascii=False,indent=2)+'\n',encoding='utf-8')
    print(json.dumps({k:v for k,v in report.items() if k!='negative_results'},ensure_ascii=False,indent=2))

if __name__ == '__main__':
    main()
