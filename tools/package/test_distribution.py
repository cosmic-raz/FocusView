"""Distribution admission rules, without building or launching a package."""
import importlib.util,pathlib,unittest
spec=importlib.util.spec_from_file_location('distribution',pathlib.Path(__file__).with_name('Build-Distribution.py'))
builder=importlib.util.module_from_spec(spec)
spec.loader.exec_module(builder)
class AdaptationAdmission(unittest.TestCase):
    def test_linked_collation_requires_both_reviewed_source_and_inventory(self):
        source='third_party/dotnet-runtime8-collation-LICENSE.txt'
        notice='licenses/project-adaptations-and-optional-notices/dotnet-runtime8-collation-LICENSE.txt'
        digest='cbff440b0d8166de75b5dae0e18498c869b3521974b37df7c7093a349e560b3a'
        names={'focusview-collation'}
        for sources,files in [({},{}),({source:digest},{}),({source:digest},{notice:{'sha256':'0'*64}}),({source:'0'*64},{notice:{'sha256':digest}})]:
            with self.assertRaises(AssertionError):builder.adaptations(names,sources,files)
        accepted=builder.adaptations(names,{source:digest},{notice:{'sha256':digest}})
        self.assertEqual(accepted[0]['notice'],notice)
        self.assertEqual(accepted[0]['license'],'MIT')
        self.assertEqual(builder.adaptations(set(),{},{}),[])
    def test_first_party_license_and_all_gate_artifact_hashes_are_verified(self):
        import tempfile
        self.assertEqual(builder.FIRST_PARTY_LICENSE,'GPL-3.0-only')
        self.assertEqual(len(builder.GATE_ARTIFACTS),3)
        self.assertNotIn('focusview_audio_effect.dll',{name for name,_ in builder.GATE_ARTIFACTS})
        with tempfile.TemporaryDirectory() as tmp:
            root=pathlib.Path(tmp)
            inputs={}
            report={}
            for idx,(name,key) in enumerate(builder.GATE_ARTIFACTS):
                p=root/name
                p.write_bytes(f'artifact-{idx}-{name}'.encode('utf8'))
                inputs[name]=p
                report[key]=builder.sha(p).upper()
            builder.verify_gate_artifacts(inputs,report)
            for name,key in builder.GATE_ARTIFACTS:
                tampered=dict(report)
                tampered[key]='0'*64
                with self.assertRaises(AssertionError):
                    builder.verify_gate_artifacts(inputs,tampered)
                missing=dict(report)
                del missing[key]
                with self.assertRaises(AssertionError):
                    builder.verify_gate_artifacts(inputs,missing)
if __name__=='__main__':unittest.main()
