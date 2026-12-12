import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

const source = readFileSync(new URL('../static/native-playback.js', import.meta.url), 'utf8');
const program = {playback_generation:9, item_id:'item', item_incarnation_id:'incarnation',
  selected_audio_variant_id:'audio', artifact_set_id:'artifact'};

test('the Android bridge binds observations and retirement to the exact execution', async () => {
  const commands = [];
  const documents = new Set();
  let finishStop;
  const port = {postMessage(raw) {
    const {id, method, body, document} = JSON.parse(raw);
    const respond = result => this.onmessage({data:JSON.stringify({id, result})});
    documents.add(document);
    if (method === 'document') { respond({accepted:true}); return; }
    if (method === 'status') { respond({platform:'android', configured:'legacy', android:{available:true}}); return; }
    commands.push(body);
    if (body.op === 'stop') finishStop = () => respond({accepted:true});
    else respond({accepted:true});
  }};
  const context = vm.createContext({
    BilikaraAndroidLocal:port, Event, EventTarget, performance, setTimeout, clearTimeout,
  });
  vm.runInContext(source, context);
  const native = context.BilikaraNativePlayback;
  assert.equal((await native.status()).configured, 'legacy');
  const seen = [];
  const open = async () => {
    const controller = native.createController({program, engine:'android', clientId:'host',
      settings:{keyShift:4}, onObservation:data => seen.push(data.type)});
    assert.equal(await controller.load({videoUrl:'/ignored-video', audioUrl:'/ignored-audio'}), true);
    return controller;
  };
  const first = await open();
  const firstLoad = commands.at(-1);
  assert.equal(firstLoad.client_id, 'host');
  // Settings travel with the load, never as a separate pre-load command.
  assert.equal(firstLoad.settings.key_shift, 4);
  assert.deepEqual(commands.map(command => command.op), ['load']);
  assert.equal(documents.size, 1, 'every request names the page document');
  const emit = observation => port.onmessage({data:JSON.stringify({observation})});
  const message = {program, execution_id:firstLoad.execution_id, seq:1, type:'ready', duration:20};
  emit({...message, program:{...program, playback_generation:8}});
  assert.equal(first.ready(), false);
  emit(message);
  assert.equal(first.ready(), true);

  const stopped = first.stop();
  assert.equal(first.disposed, true);
  emit({...message, seq:2, type:'eos'});
  assert.deepEqual(seen, ['ready']);
  assert.equal(commands.at(-1).execution_id, firstLoad.execution_id);
  finishStop();
  assert.equal(await stopped, true);

  const replacement = await open();
  const secondLoad = commands.at(-1);
  assert.notEqual(secondLoad.execution_id, firstLoad.execution_id);
  emit({...message, seq:3, type:'eos'});
  assert.equal(replacement.ended(), false);
  emit({...message, execution_id:secondLoad.execution_id, seq:2, type:'playing', frames_rendered:7});
  assert.equal(replacement.observedPlaying(), true);
  assert.equal(replacement.framesRendered(), 7);
});
