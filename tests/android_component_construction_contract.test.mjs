// Android instantiates Activities, Services, Applications, Receivers and
// Providers reflectively and attaches their Context only afterwards. Property
// initializers, init blocks and constructor defaults therefore run with a null
// base Context; any Context call there crashes before the first frame (the 0.9
// launch crash: HostExports.Diagnostics read cacheDir while MainActivity was
// being instantiated). This source contract follows the helpers that
// components construct eagerly and rejects Context use on that path.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { readFileSync, readdirSync, statSync } from 'node:fs';
import path from 'node:path';
import { root } from './desktop_construction_support.mjs';

const SOURCE = path.join(root, 'src-tauri/gen/android/app/src/main/java/com/bilikara/app');
const COMPONENT = /\b(?:Activity|AppCompatActivity|ComponentActivity|FragmentActivity|TauriActivity|WryActivity|MainActivity|Service|IntentService|Application|BroadcastReceiver|ContentProvider)\s*\(/;
const CONTEXT_TYPE = /^(?:Activity|AppCompatActivity|ComponentActivity|FragmentActivity|TauriActivity|MainActivity|Context|ContextWrapper|Service|Application)\??$/;
// Members that dereference the base Context, which is still null here.
const CONTEXT_API = ['cacheDir', 'codeCacheDir', 'filesDir', 'dataDir', 'noBackupFilesDir', 'externalCacheDir',
  'getExternalFilesDir', 'getDir', 'getDatabasePath', 'openFileInput', 'openFileOutput', 'getSystemService',
  'getSharedPreferences', 'getPreferences', 'applicationContext', 'applicationInfo', 'contentResolver',
  'packageName', 'packageManager', 'resources', 'assets', 'theme', 'getString', 'getColor', 'getDrawable',
  'mainLooper', 'mainExecutor', 'windowManager', 'layoutInflater', 'checkSelfPermission', 'startActivity',
  'startService', 'sendBroadcast', 'registerReceiver', 'bindService'];

function kotlinFiles(directory) {
  return readdirSync(directory).flatMap(name => {
    const file = path.join(directory, name);
    // generated/ is Tauri output, absent from a clean checkout.
    if (statSync(file).isDirectory()) return name === 'generated' ? [] : kotlinFiles(file);
    return name.endsWith('.kt') ? [file] : [];
  });
}

// Blank comments and string contents while keeping offsets, so braces and
// parentheses inside them never affect the structural scan.
function code(text) {
  let out = '';
  for (let i = 0; i < text.length;) {
    if (text.startsWith('//', i)) {
      while (i < text.length && text[i] !== '\n') { out += ' '; i++; }
    } else if (text.startsWith('/*', i)) {
      const end = text.indexOf('*/', i + 2); const stop = end < 0 ? text.length : end + 2;
      out += text.slice(i, stop).replace(/[^\n]/g, ' '); i = stop;
    } else if (text.startsWith('"""', i)) {
      const end = text.indexOf('"""', i + 3); const stop = end < 0 ? text.length : end + 3;
      out += '"""' + text.slice(i + 3, Math.max(i + 3, stop - 3)).replace(/[^\n]/g, ' ') + '"""'; i = stop;
    } else if (text[i] === '"' || text[i] === "'") {
      const quote = text[i]; let j = i + 1;
      while (j < text.length && text[j] !== quote && text[j] !== '\n') j += text[j] === '\\' ? 2 : 1;
      out += quote + ' '.repeat(Math.max(0, j - i - 1)) + (text[j] === quote ? quote : '');
      i = j + (text[j] === quote ? 1 : 0);
    } else { out += text[i]; i++; }
  }
  return out;
}

function closing(text, start, open, close) {
  let depth = 0;
  for (let i = start; i < text.length; i++) {
    if (text[i] === open) depth++;
    else if (text[i] === close && --depth === 0) return i;
  }
  throw new Error(`unbalanced ${open} at ${start}`);
}

// Split at separators outside (), [] and {}; keep Kotlin line continuations.
function topLevel(text, separator) {
  const parts = []; let depth = 0, start = 0;
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if ('([{'.includes(c)) depth++;
    else if (')]}'.includes(c)) depth--;
    else if (depth === 0 && separator.test(c)) {
      if (c === '\n' && /^\s*(?:\.|\?\.|\?:|&&|\|\||[+\-*/])/.test(text.slice(i + 1))) continue;
      parts.push(text.slice(start, i)); start = i + 1;
    }
  }
  parts.push(text.slice(start));
  return parts.map(part => part.trim()).filter(Boolean);
}

// Lambda and object-expression bodies run later, never during construction.
function withoutBlocks(text) {
  let out = '', depth = 0;
  for (const c of text) {
    if (c === '{') depth++;
    if (depth === 0) out += c;
    if (c === '}') depth--;
  }
  return out;
}

function parseClassText(text, file) {
  const classes = [];
  const scan = (body, outer) => {
    const header = /\b(?:(?:open|internal|private|public|abstract|data|inner|sealed)\s+)*class\s+([A-Z]\w*)/g;
    for (let match; (match = header.exec(body));) {
      let i = match.index + match[0].length;
      const visibility = /^\s*(?:private|internal|protected|public)?\s*constructor\s*/.exec(body.slice(i));
      if (visibility) i += visibility[0].length;
      while (/\s/.test(body[i] ?? '')) i++;
      let params = '';
      if (body[i] === '(') { const end = closing(body, i, '(', ')'); params = body.slice(i + 1, end); i = end + 1; }
      // The class body is the first top-level brace; a newline ends a header
      // without one unless the supertype list continues.
      let brace = -1, depth = 0;
      for (let j = i; j < body.length; j++) {
        const c = body[j];
        if (c === '(') depth++;
        else if (c === ')') depth--;
        else if (depth === 0 && c === '{') { brace = j; break; }
        else if (depth === 0 && c === '\n' && body.slice(i, j).trim() && !/[:,]\s*$/.test(body.slice(i, j))
          && !/^\s*[:,]/.test(body.slice(j + 1))) break;
      }
      if (brace < 0) continue;
      const end = closing(body, brace, '{', '}');
      const name = outer ? `${outer}.${match[1]}` : match[1];
      const inner = body.slice(brace + 1, end);
      classes.push({ name, simple: match[1], file, params, supertypes: body.slice(i, brace), body: inner });
      scan(inner, name);
      header.lastIndex = end + 1;
    }
  };
  scan(code(text), '');
  return classes;
}

function contextParams(params) {
  return topLevel(params, /,/).flatMap(param => {
    const match = /^(?:(?:private|internal|protected|public|override)\s+)?(?:va[lr]\s+)?(\w+)\s*:\s*([\w.?]+)/.exec(param);
    return match && CONTEXT_TYPE.test(match[2].split('.').pop()) ? [match[1]] : [];
  });
}

// Property initializers (delegates excluded), init blocks and constructor
// defaults: the code that runs while the object is being constructed.
function constructionCode(cls) {
  const pieces = [];
  for (const param of topLevel(cls.params, /,/)) {
    const value = /=\s*([\s\S]+)$/.exec(param);
    if (value) pieces.push({ member: 'constructor default', text: value[1] });
  }
  const skipped = /^(?:companion\s+object|object\b|@)|^(?:(?:private|internal|protected|public|override|open|abstract|inline|suspend|operator|data|inner|enum|sealed|annotation|tailrec|infix)\s+)*(?:fun|class|interface|typealias|constructor)\b/;
  for (const statement of topLevel(cls.body, /[\n;]/)) {
    if (skipped.test(statement)) continue;
    if (/^init\s*\{/.test(statement)) {
      const open = statement.indexOf('{');
      pieces.push({ member: 'init', text: statement.slice(open + 1, closing(statement, open, '{', '}')) });
      continue;
    }
    const property = /^(?:(?:private|internal|protected|public|override|open|lateinit|const)\s+)*va[lr]\s+(\w+)(?:\s*:\s*[^=]+?)?\s*(?:\bby\b[\s\S]*|=\s*([\s\S]+))?$/.exec(statement);
    if (property?.[2]) pieces.push({ member: property[1], text: property[2] });
  }
  return pieces;
}

function audit(classes) {
  const byName = new Map(classes.map(cls => [cls.name, cls]));
  const resolve = (name, scope) => {
    for (let prefix = scope; prefix; prefix = prefix.includes('.') ? prefix.slice(0, prefix.lastIndexOf('.')) : '') {
      if (byName.has(`${prefix}.${name}`)) return byName.get(`${prefix}.${name}`);
    }
    if (byName.has(name)) return byName.get(name);
    const simple = classes.filter(cls => cls.simple === name);
    return simple.length === 1 ? simple[0] : undefined;
  };
  const visited = new Set(), reached = new Set(), violations = [];
  const visit = (cls, receivers, trail) => {
    const key = `${cls.name}:${receivers.join(',')}`;
    if (visited.has(key)) return;
    visited.add(key); reached.add(cls.name);
    const receiver = receivers.includes('this')
      ? `(?:this\\.)?`
      : `(?:${receivers.join('|')})\\.`;
    for (const { member, text } of constructionCode(cls)) {
      const eager = withoutBlocks(text);
      const where = [...trail, `${cls.name}.${member}`].join(' -> ');
      for (const api of CONTEXT_API) {
        // A member read or call, not a callable reference (::) or a named argument.
        if (new RegExp(`(?<![\\w.:])${receiver}${api}\\b(?!\\s*=[^=])`).test(eager)) {
          violations.push(`${where} uses Context.${api} during construction`);
        }
      }
      for (const call of eager.matchAll(/(?<![\w.])([A-Z]\w*(?:\.[A-Z]\w*)*)\s*\(/g)) {
        const target = resolve(call[1], cls.name);
        if (!target || target === cls) continue;
        const open = call.index + call[0].length - 1;
        const args = eager.slice(open + 1, closing(eager, open, '(', ')'));
        const passed = receivers.some(name => new RegExp(name === 'this' ? '(?<![\\w.])this(?![\\w.])' : `(?<![\\w.])${name}(?![\\w])`).test(args));
        const params = contextParams(target.params);
        if (passed && params.length) visit(target, params, [...trail, `${cls.name}.${member}`]);
      }
    }
  };
  for (const cls of classes) if (COMPONENT.test(cls.supertypes)) visit(cls, ['this'], []);
  return { reached, violations };
}

test('Android components never touch their Context while being constructed', () => {
  const classes = kotlinFiles(SOURCE).flatMap(file => parseClassText(readFileSync(file, 'utf8'), path.basename(file)));
  const { reached, violations } = audit(classes);
  // Guard the scanner: the helpers MainActivity builds eagerly must be reached.
  for (const name of ['MainActivity', 'RemoteModeActivity', 'LaunchRouterActivity', 'HostPlatform', 'HostExports',
    'HostExports.Diagnostics', 'HostUpdate', 'HostWifiDetection', 'HostWebViewDiagnostics', 'HostLocalPlayback']) {
    assert.ok(reached.has(name), `construction audit did not reach ${name}; the scanner is stale`);
  }
  assert.deepEqual(violations, []);
});

test('the construction audit follows eager helpers and ignores deferred code', () => {
  const classes = parseClassText(`
    open class FixtureActivity : AppCompatActivity() {
      private val helper = Helper(this)
      private val later by lazy { Deferred(this) }
      private val callback = Runnable { cacheDir.delete() }
      private val reference = ::getString
      override fun onCreate() { filesDir.delete() }
    }
    internal class Helper(private val activity: AppCompatActivity,
      private val label: String = "x") {
      private val nested = Outer.Store(activity)
      private val safe by lazy { activity.filesDir }
    }
    class Outer {
      class Store(private val activity: AppCompatActivity) {
        private val dir = java.io.File(activity.cacheDir, "x")
      }
    }
    class Deferred(private val activity: AppCompatActivity) { private val dir = activity.filesDir }
  `, 'Fixture.kt');
  const { reached, violations } = audit(classes);
  assert.deepEqual(violations, ['FixtureActivity.helper -> Helper.nested -> Outer.Store.dir uses Context.cacheDir during construction']);
  assert.equal(reached.has('Deferred'), false);
});

// Android's GLES JNI aborted on an array-backed countdown slice on arm64.
// Accept only reviewed signatures. Array overloads take an extra offset,
// even when the array comes from a variable rather than a literal.
function compositorViolations(source) {
  const text = code(source);
  const violations = [];
  if (/\bByteBuffer\s*\.\s*wrap\b/.test(text)) violations.push('ByteBuffer.wrap');
  if (/\.\s*slice\s*\(\s*\)/.test(text)) violations.push('.slice()');
  const arity = {
    glGenTextures: 2, glGetShaderiv: 3, glGetProgramiv: 3, glUniformMatrix4fv: 4,
    glTexImage2D: 9, glTexSubImage2D: 9, glVertexAttribPointer: 6,
    glActiveTexture: 1, glAttachShader: 2, glBindTexture: 2, glBlendFunc: 2,
    glClear: 1, glClearColor: 4, glCompileShader: 1, glCreateProgram: 0, glCreateShader: 1,
    glDisable: 1, glDrawArrays: 3, glEnable: 1, glEnableVertexAttribArray: 1,
    glGetAttribLocation: 2, glGetProgramInfoLog: 1, glGetShaderInfoLog: 1,
    glGetUniformLocation: 2, glLinkProgram: 1, glShaderSource: 2,
    glTexParameteri: 3, glUseProgram: 1, glViewport: 4,
    // The overlay texture is cleared once through a framebuffer.
    glGenFramebuffers: 2, glDeleteFramebuffers: 2, glBindFramebuffer: 2,
    glFramebufferTexture2D: 5, glCheckFramebufferStatus: 1,
    // Tells whether an upload was refused; no buffer is involved.
    glGetError: 0,
  };
  for (const call of text.matchAll(/\b(gl[A-Z]\w*)\s*\(/g)) {
    const open = call.index + call[0].length - 1;
    const args = topLevel(text.slice(open + 1, closing(text, open, '(', ')')), /,/);
    if (args.length !== arity[call[1]]) violations.push(`${call[1]}(${args.length} args)`);
  }
  return violations;
}

test('HostCastCompositor uses no heap wrappers, slices or GLES array overloads', () => {
  const source = readFileSync(path.join(SOURCE, 'HostCastCompositor.kt'), 'utf8');
  assert.deepEqual(compositorViolations(source), [],
    'Use direct GlBuffers and review new GLES signatures before adding them');
});

test('the compositor audit catches array offsets even with nested calls', () => {
  assert.deepEqual(compositorViolations(`
    val data = ByteBuffer.wrap(bands, index * size, size).slice()
    GLES20.glGenTextures(2, textures, 0)
    GLES20.glGenFramebuffers(1, names, 0)
    GLES20.glUniformMatrix4fv(
      GLES20.glGetUniformLocation(program, "transform"), 1, false, matrix, offset)
  `), ['ByteBuffer.wrap', '.slice()', 'glGenTextures(3 args)', 'glGenFramebuffers(3 args)', 'glUniformMatrix4fv(5 args)']);
});
