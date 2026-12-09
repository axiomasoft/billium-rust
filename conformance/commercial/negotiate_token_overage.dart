import 'dart:convert';
import 'dart:io';
import 'capabilities_negotiator.dart';

void main(List<String> args) {
  final payload = jsonDecode(File(args.single).readAsStringSync())
      as Map<String, Object?>;
  final result = const CapabilitiesNegotiator().checkTokenOverage(
    capabilitiesPayload: payload,
    requiredRevision: '2026-12',
    expectedSpecHash:
        'sha256:852f019a75f61652efc119060941dd71e1c67bfea3509aca47778bd5a48400a2',
  );
  if (!result.compatible) {
    stderr.writeln(result.reasons.join(', '));
    exitCode = 1;
    return;
  }
  stdout.writeln('BC-ENV-47 passed');
}
