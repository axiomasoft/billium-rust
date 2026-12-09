import 'dart:convert';
import 'dart:io';

import 'capabilities_negotiator.dart';

void main(List<String> args) {
  final payload =
      jsonDecode(File(args.single).readAsStringSync()) as Map<String, Object?>;
  const revision = '2026-12';
  const hash =
      'sha256:852f019a75f61652efc119060941dd71e1c67bfea3509aca47778bd5a48400a2';

  void verify(Map<String, Object?> changes, [String? refusal]) {
    final result = const CapabilitiesNegotiator().checkTokenOverage(
      capabilitiesPayload: {...payload, ...changes},
      requiredRevision: revision,
      expectedSpecHash: hash,
    );
    final expected = refusal == null ? <String>[] : [refusal];
    if (result.compatible != (refusal == null) ||
        jsonEncode(result.reasons) != jsonEncode(expected)) {
      throw StateError('Expected $expected, received ${result.reasons}');
    }
  }

  verify({});
  for (final entry in [
    {'revision': '2026-10', 'specHash': hash},
    {'revision': revision, 'specHash': 'sha256:${'0' * 64}'},
  ]) {
    verify({
      'supportedSpecRevisions': [entry],
    }, 'spec_revision_unsupported:$revision');
  }
  verify({
    'supportedUnits': ['credit'],
  }, 'unit_unsupported:token');
  verify({
    'usageIngressSchemas': ['usage.fact.v1'],
  }, 'usage_ingress_unsupported:usage.fact.v2');
  verify({
    'ratingStrategyVersions': ['per_unit@1'],
  }, 'rating_strategy_unsupported:per_unit@2');
  final modules = (payload['enabledModules'] as List).cast<Map>();
  for (final absent in ['usage', 'rating', 'schedule', 'ledger']) {
    verify({
      'enabledModules': modules.where((m) => m['module'] != absent).toList(),
    }, 'module_disabled:$absent');
  }
  stdout.writeln('BC-ENV-47 passed');
}
