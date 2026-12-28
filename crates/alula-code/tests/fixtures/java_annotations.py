#!/usr/bin/env python3
import json, sys
traced = 'jdt://contents/lib.jar/lib/Traced.class?=app/%5C/lib.jar%3Clib(Traced.class'
audited = 'jdt://contents/lib.jar/lib/Audited.java?=app/%5C/lib.jar%3Clib(Audited.class'
sources = {
    traced: '// Source code is decompiled\npackage lib;\n@Audited\npublic @interface Traced { String value(); }',
    audited: 'package lib;\n/** Audited is retained at runtime. */\npublic @interface Audited {}'
}
sent = set()
while True:
    line = sys.stdin.buffer.readline()
    if not line: break
    size = int(line.split(b':')[1])
    sys.stdin.buffer.readline()
    request = json.loads(sys.stdin.buffer.read(size))
    if 'id' not in request: continue
    method, params = request['method'], request['params']
    if method == 'initialize':
        assert params['initializationOptions']['extendedClientCapabilities']['classFileContentsSupport']
        result = {'capabilities': {}}
    elif method == 'java/classFileContents':
        uri = params['uri']
        assert uri not in sent
        sent.add(uri)
        result = sources[uri]
    else:
        assert method == 'textDocument/definition'
        origin = params['textDocument']['uri']
        assert origin == traced or origin.endswith('/Service.java')
        row = params['position']['line']
        if origin.endswith('/Service.java') and row in (5, 6):
            # A stale local response points to a use in the same document.
            hit = dict(line=row, character=1)
            result = [dict(uri=origin, range=dict(start=hit, end=hit))]
        elif origin == traced or row == 3:
            # The range points at a Javadoc mention, not the declaration.
            position = dict(line=1, character=4)
            location = dict(start=position, end=position)
            result = [dict(targetUri=audited, targetRange=location, targetSelectionRange=location)]
        else:
            zero = dict(line=0, character=0)
            result = [dict(uri=uri, range=dict(start=zero, end=zero)) for uri in
                      ['jdt://other/lib/Traced.class', 'jdt://contents/lib/Traced.txt', traced]]
    data = json.dumps(dict(id=request['id'], jsonrpc='2.0', result=result)).encode()
    sys.stdout.buffer.write(b'Content-Length: %d\r\n\r\n' % len(data) + data)
    sys.stdout.buffer.flush()
