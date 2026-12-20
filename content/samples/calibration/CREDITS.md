# Calibration models

Test models from the Khronos Group's
[glTF-Sample-Assets](https://github.com/KhronosGroup/glTF-Sample-Assets)
repository, used to check how the engine draws materials. They are
temporary: they can be removed once rendering no longer changes. They are
the only sample assets that are not the owner's own work (see
`docs/decisions.md`): each is CC0 or CC-BY 4.0, none is non-commercial and
none was bought.

Every model was changed in the same way: each material is renamed
`M_<model>_<its name>`, because the engine names materials across all
models and these models reuse names such as "Material".

| Model | Author | Licence | Other changes |
|---|---|---|---|
| NormalTangentTest | Ed Mackey, Analytical Graphics, Inc. (2018) | [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/legalcode) | none |
| NormalTangentMirrorTest | Ed Mackey, Analytical Graphics, Inc. (2018) | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/legalcode) | none |
| MetalRoughSpheresNoTextures | Krill Gavrilov; CAD model generated with Open CASCADE Technology (2019) | [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/legalcode) | none |
| TextureCoordinateTest | Ed Mackey, Analytical Graphics, Inc. (2017) | [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/legalcode) | none |
| MultiUVTest | Hilo 3D (2017) | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/legalcode); the glTF logo it shows is a trademark of the Khronos Group | none |
| EmissiveStrengthTest | Ed Mackey, AGI (2022) | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/legalcode) | none |
| AlphaBlendModeTest | Ed Mackey, Analytical Graphics, Inc. (2018) | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/legalcode) | its three JPEG textures converted to PNG and halved to 1024 pixels, since the engine reads PNG only; the `.gltf` file names the PNG files |

The Flight Helmet (Gary Hsu, CC0 1.0, about 50 MB) is too large for the
repository: whoever wants to see it downloads its `glTF` folder into
`content/local/FlightHelmet/`, which git ignores, and places it with a file
in `content/maps/test_ground/local/`. A model placed from a `local` folder
shows in the reference images of the machine that has it.
