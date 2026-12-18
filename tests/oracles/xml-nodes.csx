#r "System.Xml"
using System;
using System.Xml;

var document = new XmlDocument();
document.LoadXml("<r>a&amp;b<![CDATA[x<y]]><![CDATA[z]]>end</r>");
foreach (XmlNode node in document.SelectNodes("/r/text()"))
    Console.WriteLine($"{node.Name}\t{node.InnerXml}\t{node.OuterXml}");
